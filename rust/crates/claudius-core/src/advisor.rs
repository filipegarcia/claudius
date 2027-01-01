//! Claude Code's advisor turns off on a fixed date, unless
//! `CLAUDE_CODE_ENABLE_DEPRECATED_ADVISOR` keeps it
//! (<https://code.claude.com/docs/en/advisor>). From then on Claudius
//! doesn't offer it, and leaves a saved `advisorModel` where it is.
//!
//! The date counts only in a program that calls [`follow_clock`] at its
//! start (the server and the native app), so a test doesn't depend on the
//! day it runs on.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

/// 2027-01-05T00:00:00Z: Claude subscriptions and Console accounts.
pub const OFF_AT_MS: i64 = 1_799_107_200_000;
/// 2027-01-20T00:00:00Z: Claude Platform on AWS, and Claude Models on
/// Google Cloud (Anthropic managed).
pub const PLATFORM_OFF_AT_MS: i64 = 1_800_403_200_000;

/// What the app says instead of offering the advisor.
pub const OFF_NOTICE: &str = "The advisor was turned off on 5 January 2027. To keep using it, set CLAUDE_CODE_ENABLE_DEPRECATED_ADVISOR=1 and restart.";

const KEEP: &str = "CLAUDE_CODE_ENABLE_DEPRECATED_ADVISOR";
const PLATFORMS: [&str; 2] = [
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
];

static FOLLOWED: AtomicBool = AtomicBool::new(false);
thread_local! {
    static FIXED: Cell<Option<i64>> = const { Cell::new(None) };
}

/// Called once by a program's `main`: the date counts from here on.
pub fn follow_clock() {
    FOLLOWED.store(true, Ordering::Relaxed);
}

/// A fixed time on this thread, for tests (`None`: none any more).
pub fn fix_clock(ms: Option<i64>) {
    FIXED.set(ms);
}

/// When the advisor turns off under `env` with each layer's `env` block on
/// top (later layers win); `None`: it stays.
pub fn off_at(env: &HashMap<String, String>, layers: &[Value]) -> Option<i64> {
    let on = |key: &str| {
        let layered = layers.iter().rev().find_map(|l| l.get("env")?.get(key));
        let value = match layered {
            Some(Value::String(s)) => Some(s.as_str()),
            Some(Value::Number(n)) => return n.as_f64() == Some(1.0),
            Some(Value::Bool(b)) => return *b,
            Some(_) => None,
            None => env.get(key).map(String::as_str),
        };
        value.is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
    };
    if on(KEEP) {
        None
    } else if PLATFORMS.iter().any(|p| on(p)) {
        Some(PLATFORM_OFF_AT_MS)
    } else {
        Some(OFF_AT_MS)
    }
}

/// Whether the advisor is still offered, given [`off_at`].
pub fn offered(off_at: Option<i64>) -> bool {
    let now = match FIXED.get() {
        Some(ms) => ms,
        None if FOLLOWED.load(Ordering::Relaxed) => crate::now_ms(),
        None => return true,
    };
    off_at.is_none_or(|at| now < at)
}

/// What a route adds to its answer from the first date on: whether the
/// advisor is offered. `None` before it, when the answer has no such key.
pub fn answer(off_at: Option<i64>) -> Option<bool> {
    (!offered(Some(OFF_AT_MS))).then(|| offered(off_at))
}

/// [`offered`] under this process's own environment, where no server has
/// said so yet.
pub fn offered_here() -> bool {
    offered(Some(OFF_AT_MS)) || offered(off_at(&claudius_agent::process_env(), &[]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn the_dates_are_the_published_ones() {
        let at = |ms| {
            chrono::DateTime::from_timestamp_millis(ms)
                .unwrap()
                .to_rfc3339()
        };
        assert_eq!(at(OFF_AT_MS), "2027-01-05T00:00:00+00:00");
        assert_eq!(at(PLATFORM_OFF_AT_MS), "2027-01-20T00:00:00+00:00");
    }

    #[test]
    fn the_environment_picks_the_date_and_a_settings_file_wins() {
        assert_eq!(off_at(&env(&[]), &[]), Some(OFF_AT_MS));
        for p in PLATFORMS {
            assert_eq!(off_at(&env(&[(p, "1")]), &[]), Some(PLATFORM_OFF_AT_MS));
        }
        assert_eq!(off_at(&env(&[(KEEP, "1")]), &[]), None);
        let keep = json!({"env": {KEEP: "1"}});
        let not = json!({"env": {KEEP: "0"}});
        assert_eq!(off_at(&env(&[]), &[json!({}), keep.clone()]), None);
        assert_eq!(off_at(&env(&[(KEEP, "1")]), &[keep, not]), Some(OFF_AT_MS));
    }

    #[test]
    fn it_is_offered_up_to_its_date() {
        assert!(offered(Some(OFF_AT_MS)), "no clock is followed");
        fix_clock(Some(OFF_AT_MS - 1));
        assert!(offered(Some(OFF_AT_MS)));
        assert_eq!(answer(Some(OFF_AT_MS)), None);
        fix_clock(Some(OFF_AT_MS));
        assert!(!offered(Some(OFF_AT_MS)));
        assert!(offered(Some(PLATFORM_OFF_AT_MS)) && offered(None));
        assert_eq!(answer(Some(OFF_AT_MS)), Some(false));
        assert_eq!(answer(None), Some(true));
        fix_clock(Some(PLATFORM_OFF_AT_MS));
        assert!(!offered(Some(PLATFORM_OFF_AT_MS)));
        fix_clock(None);
    }
}
