//! Replays `fixtures/rate_limit_panels_golden.json`, recorded from the real
//! TS by `rust/scripts/rate-limit-panels-golden.mjs` (U06e): the countdown
//! (`useResetCountdown`), the reset clock (`formatResetClock`, UTC), the
//! rendered `RateLimitHitPanel` (`hitPanel`) through
//! [`rate_limit::hit_panel`], the rendered pill's countdown and clock
//! (`pillCountdown`) through [`rate_limit::pill_countdown`] /
//! [`rate_limit::live_reset`], and `OpusHighDemandPanel`'s text.

use claudius_chat::rate_limit::{self, HitTitle, Part};
use claudius_client::{RateLimitHit, RateLimitInfo};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/rate_limit_panels_golden.json");

fn sections() -> Value {
    let v: Value = serde_json::from_str(FIXTURE).expect("the fixture parses");
    v["sections"].clone()
}

/// Every case of `name` through `f`; the mismatches, all at once.
fn replay(name: &str, f: impl Fn(&[Value]) -> Value) {
    let s = sections();
    let cases = s[name]
        .as_array()
        .unwrap_or_else(|| panic!("no section {name}"));
    assert!(!cases.is_empty(), "{name} is empty");
    let mut bad = Vec::new();
    for c in cases {
        let args = c["args"].as_array().expect("args");
        let got = f(args);
        if got != c["out"] {
            bad.push(format!(
                "{name}({}):\n  want {}\n  got  {}",
                Value::Array(args.clone()),
                c["out"],
                got
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} {name} cases differ:\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

fn utc(sec: f64) -> Option<String> {
    rate_limit::format_reset_clock_in(sec, &chrono::Utc)
}

fn resets_label(clock: Option<String>) -> Value {
    clock.map_or(Value::Null, |c| json!(format!(" \u{b7} resets {c}")))
}

#[test]
fn the_countdown_reads_as_use_reset_countdown() {
    replay("resetCountdown", |a| {
        let r = rate_limit::reset_countdown(a[0].as_f64(), a[1].as_f64().unwrap());
        json!({"countdown": r.countdown, "hasReset": r.has_reset})
    });
}

#[test]
fn the_reset_clock_is_format_reset_clock() {
    replay("formatResetClock", |a| json!(utc(a[0].as_f64().unwrap())));
}

fn part(p: &Part) -> Value {
    match p {
        Part::Muted { text, testid } => json!({"kind": "muted", "text": text, "testid": testid}),
        Part::Link { text, url, testid } => {
            json!({"kind": "link", "text": text, "href": url, "testid": testid})
        }
    }
}

#[test]
fn the_hit_panel_shows_the_ts_lines() {
    replay("hitPanel", |a| {
        let hit: RateLimitHit = serde_json::from_value(a[0].clone()).expect("a hit");
        let p = rate_limit::hit_panel(&hit, a[1].as_f64().unwrap(), a[2].as_bool().unwrap(), utc);
        let title = match &p.title {
            HitTitle::NeedsCredits(t) => json!({"needsCredits": true, "text": t, "resets": null}),
            HitTitle::CreditsExhausted => {
                json!({"needsCredits": false, "text": "Out of usage credits", "resets": null})
            }
            HitTitle::Limit { text, reset_clock } => json!({
                "needsCredits": false,
                "text": text,
                "resets": resets_label(reset_clock.clone()),
            }),
        };
        json!({
            "title": title,
            "countdown": p.countdown,
            "fallback": p.fallback_model.map(|m| format!("Now using {m}.")),
            "autoContinue": p.auto_continue.map(|t| json!({"text": t, "cancel": true})),
            "next": {
                "testid": p.next.testid,
                "parts": p.next.parts.iter().map(part).collect::<Vec<_>>(),
            },
        })
    });
}

#[test]
fn the_pill_counts_down_to_its_live_reset() {
    replay("pillCountdown", |a| {
        let info: RateLimitInfo = serde_json::from_value(a[0].clone()).expect("an info");
        let live = rate_limit::live_reset(&info);
        json!({
            "countdown": rate_limit::pill_countdown(&info, live, a[1].as_f64().unwrap()),
            "resets": resets_label(rate_limit::reset_clock(live, utc)),
        })
    });
}

#[test]
fn the_high_demand_panel_says_what_the_ts_does() {
    replay("opusHighDemand", |_| {
        let [before, code, after] = rate_limit::OPUS_HIGH_DEMAND_BODY;
        json!({
            "title": rate_limit::OPUS_HIGH_DEMAND_TITLE,
            "body": [before, {"code": code}, after],
        })
    });
}
