//! Replays `tests/fixtures/status_seams_golden.json` (recorded from the
//! real TS by `rust/scripts/status-seams-golden.mjs`, TZ=UTC) through the
//! seams' Rust ports: the done time's clock settings, the verbosity
//! labels, the session picker's label / row meta / `cwdBasename` /
//! `pickerSessions`, and the notification bell's tooltip.

use claudius_chat::verbose::Verbose;
use claudius_status::notify::{self, Permission, Prefs};
use claudius_status::seams::{self, ClockOptions, HourCycle};
use claudius_status::verbose;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/status_seams_golden.json");

fn sections() -> Value {
    serde_json::from_str::<Value>(FIXTURE).unwrap()["sections"].clone()
}

fn cases(name: &str) -> Vec<(Vec<Value>, Value)> {
    let s = sections();
    let list = s[name]
        .as_array()
        .unwrap_or_else(|| panic!("section {name}"));
    assert!(!list.is_empty(), "{name} has cases");
    list.iter()
        .map(|c| (c["args"].as_array().unwrap().clone(), c["out"].clone()))
        .collect()
}

fn arg(v: &Value) -> Option<&Value> {
    (!v.is_null()).then_some(v)
}

/// `ClockOptions` as the TS object (`{}`, `{ hourCycle, timeZone }`).
fn opts_json(o: &ClockOptions) -> Value {
    let mut m = serde_json::Map::new();
    if let Some(h) = o.hour_cycle {
        m.insert(
            "hourCycle".into(),
            json!(match h {
                HourCycle::H12 => "h12",
                HourCycle::H23 => "h23",
            }),
        );
    }
    if let Some(z) = &o.time_zone {
        m.insert("timeZone".into(), json!(z));
    }
    Value::Object(m)
}

fn opts_of(v: &Value) -> ClockOptions {
    ClockOptions {
        hour_cycle: match v.get("hourCycle").and_then(Value::as_str) {
            Some("h12") => Some(HourCycle::H12),
            Some("h23") => Some(HourCycle::H23),
            _ => None,
        },
        time_zone: v.get("timeZone").and_then(Value::as_str).map(str::to_owned),
    }
}

fn at_of(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

#[test]
fn time_zones_validate_as_intl_does() {
    for (args, out) in cases("isValidTimeZone") {
        let tz = args[0].as_str().unwrap();
        assert_eq!(
            json!(seams::is_valid_time_zone(tz)),
            out,
            "isValidTimeZone({tz:?})"
        );
    }
}

#[test]
fn clock_options_resolve_from_the_settings() {
    for (args, out) in cases("resolveClockOptions") {
        let got = seams::resolve_clock_options(arg(&args[0]), arg(&args[1]));
        assert_eq!(opts_json(&got), out, "resolveClockOptions{args:?}");
    }
}

#[test]
fn clock_times_format_in_the_hour_cycle_and_zone() {
    for (args, out) in cases("formatClockTime") {
        let got = seams::format_clock_time(at_of(&args[0]), &opts_of(&args[1]), &chrono::Utc);
        assert_eq!(json!(got), out, "formatClockTime{args:?}");
    }
}

#[test]
fn the_done_time_follows_time_format_and_time_zone() {
    for (args, out) in cases("doneClock") {
        let opts = seams::resolve_clock_options(arg(&args[0]), arg(&args[1]));
        let got = seams::format_clock_time(at_of(&args[2]), &opts, &chrono::Utc);
        assert_eq!(json!(got), out, "doneClock{args:?}");
    }
}

#[test]
fn verbosity_labels_and_descriptions_match() {
    for (args, out) in cases("verbose") {
        let lvl = Verbose::from_id(args[0].as_str().unwrap()).expect("a level");
        assert_eq!(out["label"], json!(lvl.label()));
        assert_eq!(out["description"], json!(verbose::description(lvl)));
    }
    for (args, out) in cases("isVerboseLevel") {
        let got = verbose::read_cache(args[0].as_str()).is_some();
        assert_eq!(json!(got), out, "isVerboseLevel({:?})", args[0]);
    }
}

#[test]
fn session_picker_label_meta_and_basename_match() {
    for (args, out) in cases("cwdBasename") {
        assert_eq!(json!(seams::cwd_basename(args[0].as_str().unwrap())), out);
    }
    for (args, out) in cases("sessionLabel") {
        assert_eq!(
            json!(seams::session_label(args[0].as_str())),
            out,
            "{args:?}"
        );
    }
    for (args, out) in cases("sessionMeta") {
        let accounts = if args[1] == json!(true) { 2.0 } else { 0.0 };
        let rows = seams::session_rows(std::slice::from_ref(&args[0]), None, accounts);
        assert_eq!(json!(rows[0].meta), out, "{args:?}");
    }
}

/// The recorder's `SESSIONS`.
fn recorded_sessions() -> Vec<Value> {
    vec![
        json!({ "id": "a", "cwd": "/p" }),
        json!({ "id": "b", "cwd": "/q" }),
        json!({ "id": "c", "cwd": "/p/" }),
        json!({ "id": "d" }),
        json!({ "id": "e", "cwd": "/p" }),
    ]
}

#[test]
fn picker_sessions_keep_the_root_and_the_bound_session() {
    for (args, out) in cases("pickerSessions") {
        let got: Vec<Value> =
            seams::picker_sessions(&recorded_sessions(), args[1].as_str(), args[0].as_str())
                .iter()
                .map(|s| s["id"].clone())
                .collect();
        assert_eq!(Value::Array(got), out, "{args:?}");
    }
}

#[test]
fn the_bell_tooltip_follows_permission_block_and_snooze() {
    for (args, out) in cases("notifyTitle") {
        let prefs = arg(&args[0]).map(Prefs::from_value);
        let now = args[1].as_f64().unwrap();
        let perm = match args[2].as_str().unwrap() {
            "default" => Permission::Default,
            "granted" => Permission::Granted,
            "denied" => Permission::Denied,
            _ => Permission::Unsupported,
        };
        let ws = args[3] == json!(true);
        let m = notify::notify_model(prefs.as_ref(), perm, ws, false, now, &chrono::Utc);
        assert_eq!(json!(m.blocked), out["blocked"], "{args:?}");
        assert_eq!(m.snoozed_until, out["snoozedUntil"].as_f64(), "{args:?}");
        assert_eq!(
            json!(m.blocked || m.snoozed_until.is_some()),
            out["muted"],
            "{args:?}"
        );
        assert_eq!(json!(m.trigger_title), out["triggerTitle"], "{args:?}");
    }
}
