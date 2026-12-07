//! `tests/unit/tips.test.ts`'s client half (`selectTips` is
//! claudius-core's, recorded in `spinner_tips_golden`), and the
//! `localStorage` hooks' codecs.

use super::*;

fn ids(tips: &[Tip]) -> Vec<&str> {
    tips.iter().map(|t| t.id.as_str()).collect()
}

fn set(ids: &[&str]) -> IndexSet<String> {
    ids.iter().map(|s| (*s).to_owned()).collect()
}

fn opts() -> ClientTipOptions {
    ClientTipOptions::default()
}

// ── nextTipIndex ─────────────────────────────────────────────────────────

#[test]
fn next_tip_index_advances_and_wraps() {
    assert_eq!(next_tip_index(0.0, 3), 1);
    assert_eq!(next_tip_index(1.0, 3), 2);
    assert_eq!(next_tip_index(2.0, 3), 0);
}

#[test]
fn next_tip_index_cycles_through_every_index_once_before_repeating() {
    let count = 5;
    let mut seen = std::collections::HashSet::new();
    let mut i = 0;
    for _ in 0..count {
        seen.insert(i);
        i = next_tip_index(i as f64, count);
    }
    assert_eq!(seen.len(), count);
    assert_eq!(i, 0, "back to start");
}

#[test]
fn next_tip_index_survives_garbage_input_from_a_bad_feed() {
    assert_eq!(next_tip_index(0.0, 0), 0);
    assert_eq!(next_tip_index(f64::NAN, 3), 1);
    assert_eq!(next_tip_index(f64::INFINITY, 3), 1);
    assert_eq!(next_tip_index(-1.0, 3), 0);
    assert_eq!(next_tip_index(99.0, 3), 1, "99 % 3 === 0 → next is 1");
    assert_eq!(next_tip_index(1.7, 3), 2, "floored");
    assert_eq!(next_tip_index(-4.0, 3), 0, "-4 % 3 is -1, as in JS");
}

// ── DEFAULT_TIPS ─────────────────────────────────────────────────────────

#[test]
fn default_tips_ids_are_unique_and_the_list_is_the_ts_one() {
    let tips = default_tips();
    let unique: std::collections::HashSet<_> = tips.iter().map(|t| &t.id).collect();
    assert_eq!(unique.len(), tips.len());
    assert_eq!(
        ids(tips),
        [
            "mcp",
            "skills",
            "cost",
            "schedule",
            "memory",
            "context",
            "goal",
            "files",
            "hooks",
            "plugins",
            "keybindings",
            "help",
            "focus",
            "desktop",
            "multi-claude-color-rename",
            "default-permission-mode-config",
            "powerup-onboarding",
        ]
    );
}

#[test]
fn every_default_command_is_a_real_non_destructive_slash_command() {
    // Tips can be clicked mid-turn, so their commands must not mutate or
    // destroy the session.
    let destructive = ["clear", "compact", "fork", "rename", "exit", "rewind"];
    for tip in default_tips() {
        let Some(cmd) = &tip.command else { continue };
        assert!(
            claudius_core::slash_commands::find_slash_command(cmd).is_some(),
            "tip {} → /{cmd}",
            tip.id
        );
        assert!(
            !destructive.contains(&cmd.as_str()),
            "{} is destructive",
            tip.id
        );
    }
}

#[test]
fn the_focus_and_desktop_tips_carry_their_commands() {
    let find = |id: &str| default_tips().iter().find(|t| t.id == id).unwrap();
    assert_eq!(find("focus").command.as_deref(), Some("focus"));
    assert_eq!(find("desktop").command.as_deref(), Some("desktop"));
    assert_eq!(find("plugins").run_command().as_deref(), Some("/plugin"));
}

#[test]
fn no_default_tip_suggests_custom_subagents() {
    assert!(default_tips().iter().all(|t| t.id != "agents"));
    assert!(default_tips().iter().all(|t| !t.text.contains("subagent")));
}

// ── nextTipIndexWithDismissals ───────────────────────────────────────────

fn abcd() -> Vec<Tip> {
    ["a", "b", "c", "d"]
        .iter()
        .map(|id| Tip::new(id, id))
        .collect()
}

#[test]
fn with_nothing_dismissed_it_is_next_tip_index() {
    let tips = abcd();
    let mut rng = || 0.0; // would let any dismissed tip through
    assert_eq!(
        next_tip_index_with_dismissals(0.0, &tips, &set(&[]), &mut rng),
        1
    );
    assert_eq!(
        next_tip_index_with_dismissals(3.0, &tips, &set(&[]), &mut rng),
        0
    );
}

#[test]
fn a_dismissed_tip_is_skipped_when_the_roll_says_skip() {
    let tips = abcd();
    let mut rng = || 0.5;
    assert_eq!(
        next_tip_index_with_dismissals(0.0, &tips, &set(&["b"]), &mut rng),
        2
    );
    assert_eq!(
        next_tip_index_with_dismissals(0.0, &tips, &set(&["b", "c"]), &mut rng),
        3
    );
}

#[test]
fn a_dismissed_tip_shows_on_a_roll_under_the_probability() {
    let tips = abcd();
    let mut rng = || DISMISSED_TIP_SHOW_PROBABILITY / 2.0;
    assert_eq!(
        next_tip_index_with_dismissals(0.0, &tips, &set(&["b"]), &mut rng),
        1
    );
    // The bound itself skips (`rng() < p`).
    let mut at = || DISMISSED_TIP_SHOW_PROBABILITY;
    assert_eq!(
        next_tip_index_with_dismissals(0.0, &tips, &set(&["b"]), &mut at),
        2
    );
    assert_eq!(DISMISSED_TIP_SHOW_PROBABILITY, 0.2);
}

#[test]
fn every_tip_dismissed_stops_after_one_lap() {
    let tips = abcd();
    let mut rolls = 0;
    let mut rng = || {
        rolls += 1;
        0.5
    };
    let all = set(&["a", "b", "c", "d"]);
    let r = next_tip_index_with_dismissals(0.0, &tips, &all, &mut rng);
    // The walk started at 1 and lapped back to it.
    assert_eq!(r, 1);
    assert_eq!(rolls, 4, "one roll per tip, one lap");
}

#[test]
fn an_empty_list_is_index_zero() {
    let mut rng = || 0.5;
    assert_eq!(
        next_tip_index_with_dismissals(0.0, &[], &set(&["b"]), &mut rng),
        0
    );
}

// ── selectClientTips ─────────────────────────────────────────────────────

fn gated() -> Vec<Tip> {
    let mut two = Tip::new("two-plus", "needs two sessions");
    two.min_sessions = Some(2.0);
    let mut five = Tip::new("five-plus", "needs five sessions");
    five.min_sessions = Some(5.0);
    vec![Tip::new("always", "always shown"), two, five]
}

#[test]
fn unconditional_tips_pass_at_every_session_count() {
    for n in [0.0, 1.0, 2.0, 99.0] {
        assert!(ids(&select_client_tips(&gated(), n, &opts())).contains(&"always"));
    }
}

#[test]
fn the_multi_session_tip_shows_from_its_threshold() {
    assert!(!ids(&select_client_tips(&gated(), 1.0, &opts())).contains(&"two-plus"));
    let two = select_client_tips(&gated(), 2.0, &opts());
    assert!(ids(&two).contains(&"two-plus"));
    assert!(!ids(&two).contains(&"five-plus"));
}

#[test]
fn the_bundled_multi_claude_tip_is_gated_at_two_sessions() {
    let tip = default_tips()
        .iter()
        .find(|t| t.id == "multi-claude-color-rename")
        .unwrap();
    assert_eq!(tip.min_sessions, Some(2.0));
    assert!(!ids(&select_client_tips(default_tips(), 1.0, &opts())).contains(&tip.id.as_str()));
    assert!(ids(&select_client_tips(default_tips(), 2.0, &opts())).contains(&tip.id.as_str()));
}

#[test]
fn the_plan_mode_nudge_shows_only_when_eligible() {
    let mut plan = Tip::new("plan", "make it sticky");
    plan.requires_plan_mode_nudge = true;
    let plan = [plan];
    assert!(select_client_tips(&plan, 1.0, &opts()).is_empty());
    let eligible = ClientTipOptions {
        plan_mode_nudge_eligible: true,
        ..opts()
    };
    assert_eq!(ids(&select_client_tips(&plan, 1.0, &eligible)), ["plan"]);
    let bundled = "default-permission-mode-config";
    assert!(
        default_tips()
            .iter()
            .any(|t| t.id == bundled && t.requires_plan_mode_nudge)
    );
    assert!(!ids(&select_client_tips(default_tips(), 1.0, &opts())).contains(&bundled));
    assert!(ids(&select_client_tips(default_tips(), 1.0, &eligible)).contains(&bundled));
}

#[test]
fn the_new_user_tip_shows_only_for_a_new_user() {
    let mut onboarding = Tip::new("powerup", "run /powerup");
    onboarding.requires_new_user = true;
    let onboarding = [onboarding];
    assert!(select_client_tips(&onboarding, 1.0, &opts()).is_empty());
    let new = ClientTipOptions {
        new_user: true,
        ..opts()
    };
    assert_eq!(
        ids(&select_client_tips(&onboarding, 1.0, &new)),
        ["powerup"]
    );
    let bundled = "powerup-onboarding";
    assert!(
        default_tips()
            .iter()
            .any(|t| t.id == bundled && t.requires_new_user)
    );
    assert!(!ids(&select_client_tips(default_tips(), 1.0, &opts())).contains(&bundled));
    assert!(ids(&select_client_tips(default_tips(), 1.0, &new)).contains(&bundled));
}

fn cooling(id: &str, cooldown: Option<f64>) -> Tip {
    let mut t = Tip::new(id, id);
    t.cooldown_sessions = cooldown;
    t
}

fn shown_at(startup: f64, last: &[(&str, f64)]) -> ClientTipOptions {
    ClientTipOptions {
        startup_count: Some(startup),
        last_shown_at: Some(last.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()),
        ..opts()
    }
}

#[test]
fn a_tip_inside_its_cooldown_is_hidden() {
    // Last shown at launch 4, cooldown 3: hidden until launch 7.
    let tips = [cooling("a", Some(3.0)), cooling("b", None)];
    assert_eq!(
        ids(&select_client_tips(
            &tips,
            1.0,
            &shown_at(5.0, &[("a", 4.0)])
        )),
        ["b"]
    );
    assert_eq!(
        ids(&select_client_tips(
            &tips,
            1.0,
            &shown_at(6.0, &[("a", 4.0)])
        )),
        ["b"]
    );
}

#[test]
fn the_tip_shows_again_once_its_cooldown_has_elapsed() {
    let tips = [cooling("a", Some(3.0))];
    assert_eq!(
        ids(&select_client_tips(
            &tips,
            1.0,
            &shown_at(7.0, &[("a", 4.0)])
        )),
        ["a"]
    );
}

#[test]
fn no_cooldown_never_shown_or_no_data_is_visible() {
    let tips = [cooling("a", Some(3.0)), cooling("b", None)];
    assert_eq!(
        ids(&select_client_tips(&tips, 1.0, &shown_at(5.0, &[]))),
        ["a", "b"]
    );
    assert_eq!(ids(&select_client_tips(&tips, 1.0, &opts())), ["a", "b"]);
    // A zero cooldown, or no startup count, hides nothing.
    let zero = [cooling("a", Some(0.0))];
    assert_eq!(
        ids(&select_client_tips(
            &zero,
            1.0,
            &shown_at(5.0, &[("a", 5.0)])
        )),
        ["a"]
    );
    // Even one recorded at a later launch than this one (a cleared count):
    // only a positive cooldown gates.
    assert_eq!(
        ids(&select_client_tips(
            &zero,
            1.0,
            &shown_at(5.0, &[("a", 9.0)])
        )),
        ["a"]
    );
    let no_count = ClientTipOptions {
        startup_count: None,
        ..shown_at(5.0, &[("a", 5.0)])
    };
    assert_eq!(ids(&select_client_tips(&tips, 1.0, &no_count)), ["a", "b"]);
}

// ── the event's list, and the rotation ChatSurface hands SpinnerTip ──────

#[test]
fn the_event_list_reads_objects_and_their_typed_fields() {
    let v = serde_json::json!([
        {"id": "custom:x", "text": "X", "label": "Team", "priority": 2, "cooldownSessions": 1},
        "not a tip",
        {"id": "m", "text": "M", "command": "mcp", "minSessions": 2,
         "requiresPlanModeNudge": 1, "requiresNewUser": false},
        {"id": 5, "text": ["?"], "command": 3},
    ]);
    let tips = tips_from_json(Some(&v));
    assert_eq!(ids(&tips), ["custom:x", "m", ""]);
    assert_eq!(tips[0].prefix(), "Team");
    assert_eq!(tips[0].priority, Some(2.0));
    assert!(tips[0].has_cooldown());
    assert_eq!(tips[1].prefix(), "Tip");
    assert_eq!(tips[1].run_command().as_deref(), Some("/mcp"));
    assert_eq!(tips[1].min_sessions, Some(2.0));
    assert!(tips[1].requires_plan_mode_nudge && !tips[1].requires_new_user);
    assert_eq!(
        (tips[2].text.as_str(), tips[2].command.as_deref()),
        ("", None)
    );
    assert!(tips_from_json(None).is_empty());
    assert!(tips_from_json(Some(&serde_json::json!({"id": "a"}))).is_empty());
    let mut empty = Tip::new("e", "E");
    empty.command = Some(String::new());
    assert_eq!(empty.run_command(), None, "`tip.command &&`");
    assert!(!cooling("z", Some(0.0)).has_cooldown());
}

fn ctx(open_tabs: usize, startup: f64) -> TipContext {
    TipContext {
        open_tabs,
        startup_count: startup,
        ..TipContext::default()
    }
}

#[test]
fn the_rotation_falls_back_to_the_defaults_before_the_event() {
    let r = rotation(&[], &ctx(1, 50.0));
    // The gated defaults: no multi-tab, plan-mode or new-user tip.
    assert_eq!(r.len(), default_tips().len() - 3);
    assert!(!ids(&r).contains(&"multi-claude-color-rename"));
    let r = rotation(&[], &ctx(2, 3.0));
    assert!(ids(&r).contains(&"multi-claude-color-rename"));
    assert!(ids(&r).contains(&"powerup-onboarding"), "launch 3 < 10");
    let ten = rotation(&[], &ctx(1, 10.0));
    assert!(!ids(&ten).contains(&"powerup-onboarding"), "launch 10");
    let mut eligible = ctx(1, 50.0);
    eligible.plan_mode_nudge_eligible = true;
    assert!(ids(&rotation(&[], &eligible)).contains(&"default-permission-mode-config"));
}

#[test]
fn the_rotation_uses_the_sessions_list_and_the_defaults_when_the_filter_empties_it() {
    let session = [cooling("custom:a", Some(2.0))];
    assert_eq!(ids(&rotation(&session, &ctx(1, 5.0))), ["custom:a"]);
    // Shown at this launch: the cooldown hides it, and SpinnerTip falls
    // back to the unfiltered defaults.
    let mut c = ctx(1, 5.0);
    c.last_shown_at.insert("custom:a".into(), 5.0);
    let r = rotation(&session, &c);
    assert_eq!(r, default_tips());
}

// ── localStorage ─────────────────────────────────────────────────────────

#[test]
fn dismissals_read_a_json_array_of_strings() {
    assert!(read_dismissals(None).is_empty());
    assert!(read_dismissals(Some("")).is_empty());
    assert!(read_dismissals(Some("{bad")).is_empty());
    assert!(read_dismissals(Some(r#"{"a":1}"#)).is_empty());
    assert_eq!(
        read_dismissals(Some(r#"["b",1,"a","b",null]"#)),
        set(&["b", "a"])
    );
}

#[test]
fn dismissing_adds_the_id_and_writes_the_array() {
    assert_eq!(dismissed_with(None, "mcp").as_deref(), Some(r#"["mcp"]"#));
    assert_eq!(
        dismissed_with(Some(r#"["a"]"#), "b").as_deref(),
        Some(r#"["a","b"]"#)
    );
    assert_eq!(
        dismissed_with(Some(r#"["a","b"]"#), "a").as_deref(),
        Some(r#"["a","b"]"#)
    );
    assert_eq!(write_dismissals(&IndexSet::new()), None, "removeItem");
}

#[test]
fn last_shown_reads_an_objects_finite_numbers() {
    assert!(read_last_shown(None).is_empty());
    assert!(read_last_shown(Some("[1]")).is_empty());
    assert!(read_last_shown(Some("nope")).is_empty());
    let m = read_last_shown(Some(r#"{"a":3,"b":"4","c":1.5,"d":null}"#));
    assert_eq!(
        m.into_iter().collect::<Vec<_>>(),
        [("a".to_owned(), 3.0), ("c".to_owned(), 1.5)]
    );
}

#[test]
fn recording_a_shown_tip_writes_once_per_launch() {
    assert_eq!(record_shown(None, "a", 3.0).as_deref(), Some(r#"{"a":3}"#));
    assert_eq!(record_shown(Some(r#"{"a":3}"#), "a", 3.0), None);
    assert_eq!(
        record_shown(Some(r#"{"a":3,"b":1}"#), "a", 4.0).as_deref(),
        Some(r#"{"a":4,"b":1}"#),
        "a known key keeps its place"
    );
    assert_eq!(
        record_shown(Some(r#"{"a":3}"#), "b", 4.0).as_deref(),
        Some(r#"{"a":3,"b":4}"#)
    );
}

#[test]
fn the_startup_count_is_parse_int_and_bumps_to_the_cap() {
    assert_eq!(read_startup_count(None), 0.0);
    assert_eq!(read_startup_count(Some("")), 0.0);
    assert_eq!(read_startup_count(Some("7")), 7.0);
    assert_eq!(read_startup_count(Some(" 12abc")), 12.0);
    assert_eq!(read_startup_count(Some("-3")), 0.0);
    assert_eq!(read_startup_count(Some("x")), 0.0);
    assert_eq!(bumped_startup_count(None), "1");
    assert_eq!(bumped_startup_count(Some("9")), "10");
    assert_eq!(bumped_startup_count(Some("99")), "100");
    assert_eq!(bumped_startup_count(Some("100")), "100");
    assert_eq!(bumped_startup_count(Some("250")), "100");
    assert_eq!(MAX_STARTUP_COUNT, 100.0);
}
