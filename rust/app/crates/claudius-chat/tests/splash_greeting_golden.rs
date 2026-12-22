//! The splash's greeting against the TS (T07b2d): `lib/client/greeting.ts`'s
//! `timeBand` and `greetingFor`, recorded by
//! `rust/scripts/splash-greeting-golden.mjs` under node 22 into
//! `tests/fixtures/splash_greeting_golden.json`, replayed through
//! [`claudius_chat::splash`].

use claudius_chat::splash::{Band, greeting_for, time_band};
use serde_json::Value;

fn golden() -> Value {
    let text = include_str!("fixtures/splash_greeting_golden.json");
    serde_json::from_str(text).expect("the golden is JSON")
}

#[test]
fn every_hour_falls_in_the_ts_band() {
    let g = golden();
    let bands = g["bands"].as_array().unwrap();
    assert_eq!(bands.len(), 24);
    for (hour, want) in bands.iter().enumerate() {
        let got = match time_band(hour as u32) {
            Band::Morning => "morning",
            Band::Afternoon => "afternoon",
            Band::Evening => "evening",
            Band::Night => "night",
        };
        assert_eq!(Some(got), want.as_str(), "hour {hour}");
    }
}

#[test]
fn every_greeting_is_the_ts_one() {
    let g = golden();
    let cases = g["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 4 * 7 * 42);
    for c in cases {
        let hour = c[0].as_u64().unwrap() as u32;
        let seed = c[1].as_i64().unwrap();
        let name = c[2].as_str();
        assert_eq!(
            greeting_for(name, hour, seed),
            c[3].as_str().unwrap(),
            "{c}"
        );
    }
}
