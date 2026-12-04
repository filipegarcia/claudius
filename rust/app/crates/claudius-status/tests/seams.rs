//! The seams' pure rules (U09c), each test named after the rule, the TS
//! line in the function's doc: the workspace switch's target, the agent
//! list's request and reply, the notification prefs' bodies and their
//! optimistic update, the workspace PATCHes, the verbosity reconcile and
//! save, focus and copy session ID, the clock's text.

use claudius_chat::verbose::Verbose;
use claudius_client::effect::FetchOutcome;
use claudius_status::notify::{self, Patch, Permission, Prefs};
use claudius_status::seams::{
    self, AgentEntry, ClockOptions, Focus, HourCycle, Mark, WorkspaceEntry,
};
use claudius_status::verbose;
use serde_json::{Value, json};

fn ok(body: Value) -> FetchOutcome {
    FetchOutcome::Response {
        status: 200,
        body: body.to_string(),
    }
}

fn status(code: u16, body: &str) -> FetchOutcome {
    FetchOutcome::Response {
        status: code,
        body: body.into(),
    }
}

fn failed() -> FetchOutcome {
    FetchOutcome::Failed("Failed to fetch".into())
}

fn ws(id: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        id: id.into(),
        name: format!("ws {id}"),
        root_path: format!("/{id}"),
        mark: Mark::Letter {
            letter: "W".into(),
            color: "#000".into(),
        },
        defaults: Value::Null,
    }
}

// ------------------------------------------------------ the workspace chip

#[test]
fn a_switch_lands_on_the_workspace_page_under_its_id() {
    assert_eq!(seams::workspace_switch_url("wks_ab"), "/wks_ab/workspace");
    assert_eq!(seams::select_target("wks_ab", "/"), "/wks_ab");
    assert_eq!(seams::select_target("wks_ab", "/wks_ab/git"), "/wks_ab/git");
}

#[test]
fn a_route_already_starting_with_the_id_is_kept_as_a_plain_prefix() {
    // `route.startsWith(`/${id}`)`: an id that prefixes the route.
    assert_eq!(seams::select_target("w", "/workspace"), "/workspace");
}

#[test]
fn the_active_row_is_the_selected_workspace_else_the_chips() {
    let items = [ws("a"), ws("b")];
    let rows = seams::workspace_rows(&items, Some("b"), &items[0]);
    assert_eq!(
        rows.iter().map(|r| r.active).collect::<Vec<_>>(),
        [false, true]
    );
    let rows = seams::workspace_rows(&items, None, &items[0]);
    assert_eq!(
        rows.iter().map(|r| r.active).collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn the_chip_tooltip_names_the_workspace_and_its_root() {
    assert_eq!(
        seams::workspace_title(&ws("a")),
        "Workspace: ws a\n/a\n\nClick to switch workspace."
    );
}

// ------------------------------------------------------- the session picker

#[test]
fn the_session_trigger_tooltip_is_the_whole_id() {
    assert_eq!(seams::session_title(Some("abc")), "Session abc");
    assert_eq!(seams::session_title(None), "Switch session");
    assert_eq!(seams::session_title(Some("")), "Switch session");
    assert_eq!(seams::sessions_header(3), "Sessions (3)");
}

#[test]
fn a_session_title_that_isnt_a_string_reads_untitled() {
    let rows = seams::session_rows(&[json!({ "id": "x", "title": 5 })], None, 0.0);
    assert_eq!(rows[0].title, None);
}

#[test]
fn the_account_label_shows_with_two_accounts_or_more() {
    let s = [json!({ "id": "x", "accountLabel": "Work" })];
    assert_eq!(seams::session_rows(&s, None, 1.0)[0].meta, "x");
    assert_eq!(seams::session_rows(&s, None, 2.0)[0].meta, "x \u{b7} Work");
}

// ------------------------------------------------------- the agent picker

#[test]
fn the_agent_list_url_encodes_the_session_id() {
    assert_eq!(
        seams::agents_url(Some("a b/c")).as_deref(),
        Some("/api/sessions/a%20b%2Fc/agents")
    );
    assert_eq!(seams::agents_url(None), None);
    assert_eq!(seams::agents_url(Some("")), None);
}

#[test]
fn an_agent_reply_lists_its_agents_and_anything_else_none() {
    let list = seams::agents_from(&ok(json!({ "agents": [
        { "name": "a", "description": "d", "model": "m" },
        { "name": "b", "description": "", "model": null },
    ] })));
    assert_eq!(
        list,
        vec![
            AgentEntry {
                name: "a".into(),
                description: Some("d".into()),
                model: Some("m".into())
            },
            AgentEntry {
                name: "b".into(),
                description: None,
                model: None
            },
        ]
    );
    assert!(seams::agents_from(&status(500, r#"{"agents":[{"name":"x"}]}"#)).is_empty());
    assert!(seams::agents_from(&failed()).is_empty());
    assert!(seams::agents_from(&status(200, "nope")).is_empty());
    assert!(seams::agents_from(&ok(json!({ "agents": {} }))).is_empty());
    assert!(seams::agents_from(&ok(json!(null))).is_empty());
}

#[test]
fn the_checked_agent_row_is_the_current_agent_or_the_default() {
    assert!(seams::agent_checked(None, None));
    assert!(!seams::agent_checked(Some("a"), None));
    assert!(seams::agent_checked(Some("a"), Some("a")));
}

// ------------------------------------------------------- focus and copy

#[test]
fn the_focus_toggle_titles_and_labels_follow_the_level() {
    assert!(Focus::Off.title().starts_with("Focus mode"));
    assert!(Focus::Focus.title().starts_with("Zen mode"));
    assert!(Focus::Zen.title().starts_with("Exit Zen mode"));
    assert_eq!(Focus::Zen.label(), "Zen Mode");
    assert_eq!(Focus::Focus.label(), "Focus");
    assert!(!Focus::Off.pressed() && Focus::Focus.pressed() && Focus::Zen.pressed());
    assert_eq!(Focus::Focus.as_str(), "focus");
}

#[test]
fn copy_session_id_says_copied_after_a_copy() {
    assert_eq!(seams::copy_label(false), "Copy session ID");
    assert_eq!(seams::copy_label(true), "Copied");
    assert_eq!(seams::copy_title("s1"), "Copy session ID: s1");
}

// ------------------------------------------------------------ the clock

#[test]
fn the_twelve_hour_clock_has_no_padding_and_the_24_hour_one_pads() {
    assert_eq!(seams::clock_text(0, 5, None), "12:05 AM");
    assert_eq!(seams::clock_text(12, 0, Some(HourCycle::H12)), "12:00 PM");
    assert_eq!(seams::clock_text(0, 5, Some(HourCycle::H23)), "00:05");
    assert_eq!(seams::clock_text(23, 59, Some(HourCycle::H23)), "23:59");
}

#[test]
fn an_invalid_date_has_no_clock() {
    let o = ClockOptions::default();
    assert_eq!(seams::format_clock_time(f64::NAN, &o, &chrono::Utc), None);
    assert_eq!(
        seams::format_clock_time(8.64e15 + 1.0, &o, &chrono::Utc),
        None
    );
}

/// ICU's legacy three-letter ids are zones of their own, not
/// abbreviations: Node 22 formats T0 in `IST` as Asia/Calcutta, `ECT` as
/// Europe/Paris, `CTT` as Asia/Shanghai and `PST` as America/Los_Angeles.
#[test]
fn icu_legacy_ids_tell_the_time_of_their_mapped_zones() {
    const T0: f64 = 1_795_683_600_000.0;
    for (tz, want) in [
        ("IST", "14:30"),
        ("ECT", "10:00"),
        ("CTT", "17:00"),
        ("PST", "01:00"),
    ] {
        let o = ClockOptions {
            hour_cycle: Some(HourCycle::H23),
            time_zone: Some(tz.into()),
        };
        assert_eq!(
            seams::format_clock_time(T0, &o, &chrono::Utc).as_deref(),
            Some(want),
            "{tz}"
        );
    }
}

/// `new Date(ms)` truncates toward zero (TimeClip): -0.5 ms is midnight,
/// -60000.5 ms is a minute before it (Node 22: `00:00`, `23:59`).
#[test]
fn a_fractional_time_truncates_toward_zero() {
    let o = ClockOptions {
        hour_cycle: Some(HourCycle::H23),
        time_zone: Some("UTC".into()),
    };
    let at = |ms: f64| seams::format_clock_time(ms, &o, &chrono::Utc);
    assert_eq!(at(-0.5).as_deref(), Some("00:00"));
    assert_eq!(at(-60_000.5).as_deref(), Some("23:59"));
}

// ------------------------------------------------- the notification menu

#[test]
fn blocking_clears_the_snooze_and_unblocking_sends_the_flag_alone() {
    assert_eq!(
        Patch::toggle_block(false).body(),
        r#"{"blocked":true,"snoozeMinutes":null}"#
    );
    assert_eq!(Patch::toggle_block(true).body(), r#"{"blocked":false}"#);
    assert_eq!(
        Patch::snooze(60.0).body(),
        r#"{"snoozeMinutes":60,"blocked":false}"#
    );
    assert_eq!(Patch::clear_snooze().body(), r#"{"snoozeMinutes":null}"#);
}

#[test]
fn the_optimistic_prefs_start_from_unblocked_and_snooze_from_now() {
    let p = Patch::snooze(15.7).apply(None, "s1", 1000.0);
    assert_eq!(
        p.snooze_until,
        Some(1000.0 + 15.0 * 60_000.0),
        "minutes floored"
    );
    assert!(!p.blocked);
    assert_eq!(p.raw["sessionId"], json!("s1"));
    let q = Patch::toggle_block(false).apply(Some(&p), "s1", 2000.0);
    assert!(q.blocked);
    assert_eq!(q.snooze_until, None, "blocking clears the snooze");
    let r = Patch::toggle_block(true).apply(Some(&q), "s1", 3000.0);
    assert!(!r.blocked);
}

#[test]
fn a_prefs_reply_counts_only_when_ok_and_json() {
    assert!(notify::prefs_from(&ok(json!({ "blocked": true }))).is_some_and(|p| p.blocked));
    assert!(notify::prefs_from(&status(500, "{}")).is_none());
    assert!(notify::prefs_from(&status(200, "x")).is_none());
    assert!(notify::prefs_from(&failed()).is_none());
    assert_eq!(
        notify::prefs_url("a b"),
        "/api/sessions/a b/notification-prefs"
    );
}

#[test]
fn snooze_rows_check_the_preset_within_two_minutes_and_disable_while_blocked_or_loading() {
    let now = 10_000_000.0;
    let prefs = Prefs::from_value(&json!({ "snoozeUntil": now + 60.0 * 60_000.0 + 90_000.0 }));
    let m = notify::notify_model(
        Some(&prefs),
        Permission::Granted,
        true,
        false,
        now,
        &chrono::Utc,
    );
    let checked: Vec<bool> = m.snoozes.iter().map(|s| s.2).collect();
    assert_eq!(checked, [false, true, false, false]);
    assert!(!m.snooze_disabled);
    let loading = notify::notify_model(None, Permission::Granted, true, true, now, &chrono::Utc);
    assert!(loading.snooze_disabled);
    let blocked = Prefs::from_value(&json!({ "blocked": true }));
    let b = notify::notify_model(
        Some(&blocked),
        Permission::Granted,
        true,
        false,
        now,
        &chrono::Utc,
    );
    assert!(b.snooze_disabled && !b.bell_on);
}

#[test]
fn the_bell_is_on_only_when_enabled_granted_and_unmuted() {
    let m = |perm, ws| notify::notify_model(None, perm, ws, false, 1.0, &chrono::Utc).bell_on;
    assert!(m(Permission::Granted, true));
    assert!(!m(Permission::Granted, false));
    assert!(!m(Permission::Default, true));
    assert!(!m(Permission::Denied, true));
    let d = notify::notify_model(None, Permission::Denied, true, false, 1.0, &chrono::Utc);
    assert!(d.denied && d.supported);
    let u = notify::notify_model(
        None,
        Permission::Unsupported,
        true,
        false,
        1.0,
        &chrono::Utc,
    );
    assert!(!u.supported);
}

#[test]
fn the_locale_time_is_en_us_with_seconds() {
    assert_eq!(notify::locale_time(0.0, &chrono::Utc), "12:00:00 AM");
    assert_eq!(
        notify::locale_time(13.0 * 3_600_000.0 + 5_000.0, &chrono::Utc),
        "1:00:05 PM"
    );
}

#[test]
fn workspace_notifications_are_on_unless_explicitly_false() {
    assert!(notify::workspace_enabled(&Value::Null));
    assert!(notify::workspace_enabled(&json!({ "notifications": {} })));
    assert!(notify::workspace_enabled(
        &json!({ "notifications": { "enabled": 0 } })
    ));
    assert!(!notify::workspace_enabled(
        &json!({ "notifications": { "enabled": false } })
    ));
}

#[test]
fn the_notifications_patch_keeps_the_other_defaults_and_their_order() {
    let defaults =
        json!({ "a": 1, "notifications": { "onClick": "jump", "enabled": false }, "z": 2 });
    let (url, body) = notify::set_enabled_request("wks_1", &defaults, true);
    assert_eq!(url, "/api/workspaces/wks_1");
    assert_eq!(
        body,
        r#"{"defaults":{"a":1,"notifications":{"onClick":"jump","enabled":true},"z":2}}"#
    );
    let (_, body) = notify::set_enabled_request("w", &Value::Null, false);
    assert_eq!(body, r#"{"defaults":{"notifications":{"enabled":false}}}"#);
}

// ---------------------------------------------------------- the verbosity

#[test]
fn the_cache_holds_a_level_per_workspace() {
    assert_eq!(verbose::cache_key("wks_1"), "claudius.verbose.wks_1");
    assert_eq!(verbose::read_cache(Some("compact")), Some(Verbose::Compact));
    assert_eq!(verbose::read_cache(Some("loud")), None);
    assert_eq!(verbose::read_cache(None), None);
}

#[test]
fn the_server_level_wins_and_a_missing_one_is_the_default() {
    let w = |d: Value| verbose::server_level(&ok(json!({ "defaults": d })));
    assert_eq!(w(json!({ "verbose": "compact" })), Some(Verbose::Compact));
    assert_eq!(w(json!({ "verbose": "loud" })), Some(Verbose::Normal));
    assert_eq!(w(Value::Null), Some(Verbose::Normal));
    assert_eq!(verbose::server_level(&status(404, "{}")), None);
    assert_eq!(verbose::server_level(&failed()), None);
    assert_eq!(verbose::server_level(&ok(Value::Null)), None);
}

#[test]
fn saving_a_level_patches_the_read_defaults_or_the_level_alone() {
    let read = ok(json!({ "defaults": { "model": "x", "verbose": "normal" } }));
    assert_eq!(
        verbose::patch_body(&read, Verbose::Compact).as_deref(),
        Some(r#"{"defaults":{"model":"x","verbose":"compact"}}"#)
    );
    assert_eq!(
        verbose::patch_body(&status(500, ""), Verbose::Verbose).as_deref(),
        Some(r#"{"defaults":{"verbose":"verbose"}}"#)
    );
    assert_eq!(verbose::patch_body(&failed(), Verbose::Verbose), None);
    assert_eq!(
        verbose::patch_body(&status(200, "x"), Verbose::Verbose),
        None
    );
    assert!(verbose::trigger_title(Verbose::Normal).starts_with("Verbosity: Normal\n"));
}
