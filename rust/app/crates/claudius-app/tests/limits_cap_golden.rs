//! Replays `tests/fixtures/limits_cap_golden.json`, recorded from the TS by
//! `rust/scripts/limits-cap-golden.mjs`: ChatSurface's `capBreached` block
//! (ChatSurface.tsx:468–479) over the hook's state, the session's usage and
//! id, and `todayKey()` (:91) at each case's instant and zone (the day the
//! override key is read under; `today_key_in` itself is golden-tested
//! against the same `todayKey` in claudius-core's limits_pricing_golden).

use claudius_app::limits::cap_facts;
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/limits_cap_golden.json")).unwrap()
}

fn id(c: &Value) -> Option<&str> {
    c["sessionId"].as_str()
}

#[test]
fn the_cap_reads_as_chat_surface_reads_it() {
    let fx = fixture();
    let cases = fx["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 306);
    let (mut breached, mut overridden) = (0, 0);
    for c in cases.iter().filter(|c| c["out"].get("threw").is_none()) {
        let (state, usage, day) = (&c["state"], &c["usage"], c["day"].as_str().unwrap());
        let f = cap_facts(state, usage, id(c), day);
        let out = &c["out"];
        assert_eq!(f.cap, out["sessionCapUsd"], "cap: {c}");
        assert_eq!(f.spent, out["sessionSpentUsd"], "spent: {c}");
        assert_eq!(f.overridden, out["sessionOverridden"], "overridden: {c}");
        assert_eq!(f.breached, out["capBreached"], "breached: {c}");
        // The key the override is read under: `session:<id>:<today>`, for a
        // truthy id.
        let key = id(c)
            .filter(|s| !s.is_empty())
            .map(|s| format!("session:{s}:{day}"));
        assert_eq!(out["overrideKey"].as_str(), key.as_deref(), "key: {c}");
        breached += usize::from(f.breached);
        overridden += usize::from(f.overridden);
    }
    // The matrix reaches both sides of every condition.
    assert_eq!((breached, overridden), (100, 13));
}

#[test]
fn an_override_lifts_the_cap_for_its_local_day_only() {
    let fx = fixture();
    let days: Vec<&Value> = fx["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["section"] == "days")
        .collect();
    assert_eq!(days.len(), 13);
    for c in days {
        let day = c["day"].as_str().unwrap();
        let f = cap_facts(&c["state"], &c["usage"], id(c), day);
        // The override is for 2001-02-03: that local day lifts the cap, the
        // next one doesn't.
        assert_eq!(f.breached, day != "2001-02-03", "{c}");
        assert_eq!(f.breached, c["out"]["capBreached"], "{c}");
    }
}

/// Where the render throws (a state without `limits`, or without
/// `overrides` once there's a key to read), the Rust reads no override,
/// and no cap where `limits` isn't readable (a deliberate difference: the
/// TS chat would fall to its error boundary).
#[test]
fn what_the_render_throws_on_reads_as_no_cap_or_no_override() {
    let fx = fixture();
    let threw: Vec<&Value> = fx["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["out"].get("threw").is_some())
        .collect();
    assert_eq!(threw.len(), 12);
    for c in threw {
        let f = cap_facts(&c["state"], &c["usage"], id(c), c["day"].as_str().unwrap());
        assert!(!f.overridden, "{c}");
        let cap_readable = c["state"]["limits"]["sessionUsd"].is_number();
        assert_eq!(f.breached, cap_readable, "{c}");
    }
}
