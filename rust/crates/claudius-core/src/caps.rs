//! The caps a user sets (spend, turns, tokens, tool calls): what their typed
//! or stored values mean. A value that isn't an amount is an error, never
//! "no cap".

use claudius_agent::js;
use serde_json::{Map, Value};

use crate::db_agents;

/// A workspace's cap defaults, and whether each counts something.
pub const WORKSPACE_CAPS: [(&str, &str, bool); 3] = [
    ("maxBudgetUsd", "Spend cap", false),
    ("taskBudgetTokens", "Token budget", true),
    ("maxTurns", "Max turns", true),
];

/// The caps of a limits file.
pub const LIMIT_CAPS: [&str; 4] = [
    "projectDailyUsd",
    "sessionUsd",
    "maxWebSearches",
    "maxSubagents",
];

/// What a cap's text says: `None` for an empty one or 0 (no cap). `counts`:
/// only whole numbers.
pub fn parse(text: &str, counts: bool) -> Result<Option<f64>, &'static str> {
    let text = js::trim(text);
    if text.is_empty() {
        return Ok(None);
    }
    let n = js::to_number(text);
    if !n.is_finite() || n < 0. {
        return Err(if counts {
            "must be a whole number, such as 20"
        } else {
            "must be an amount such as 2.50, without a comma or a currency sign"
        });
    }
    if counts && n.fract() != 0. {
        return Err("must be a whole number of 1 or more");
    }
    Ok((n > 0.).then_some(n))
}

/// A cap whose value doesn't say how much.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAnAmount;

/// A cap as it is stored or sent: a number, or a text that reads as one.
/// `Err`: neither.
pub fn stored(v: Option<&Value>) -> Result<Option<f64>, NotAnAmount> {
    match v {
        None | Some(Value::Null) => Ok(None),
        // The sentinels for what `JSON.parse` reads as Infinity.
        Some(v) if db_agents::infinity(v).is_some() => Err(NotAnAmount),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(n) if n < 0. => Err(NotAnAmount),
            n => Ok(n),
        },
        Some(Value::String(s)) => parse(s, false).map_err(|_| NotAnAmount),
        Some(_) => Err(NotAnAmount),
    }
}

/// Whether `v` is a list of texts.
pub fn is_texts(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|a| a.iter().all(db_agents::is_string))
}

/// What a save of a workspace's `defaults` brings in that wouldn't be used
/// as it reads: `(key, reason)`. What `current` already has is left alone.
pub fn defaults_problems(
    current: Option<&Value>,
    next: Option<&Value>,
) -> Vec<(&'static str, String)> {
    let none = Map::new();
    let had = current.and_then(Value::as_object).unwrap_or(&none);
    let Some(next) = next.and_then(Value::as_object) else {
        return Vec::new();
    };
    let new = |key: &str| {
        let v = next.get(key).filter(|v| !v.is_null())?;
        (had.get(key) != Some(v)).then_some(v)
    };
    let mut out = Vec::new();
    for (key, label, counts) in WORKSPACE_CAPS {
        let Some(v) = new(key) else { continue };
        let least = if counts { 1. } else { f64::MIN_POSITIVE };
        let ok = db_agents::infinity(v).is_none()
            && v.is_number()
            && v.as_f64()
                .is_some_and(|n| n.is_finite() && n >= least && (!counts || n.fract() == 0.));
        if !ok {
            let what = if counts {
                "a whole number of 1 or more"
            } else {
                "a number above 0"
            };
            out.push((key, format!("{label} ({key}) must be {what}")));
        }
    }
    let key = "sandboxNetworkAllowedDomains";
    if new(key).is_some_and(|v| !is_texts(v)) {
        out.push((
            key,
            format!("The network allow-list ({key}) must be a list of texts"),
        ));
    }
    out
}

/// The caps in a workspace's defaults that can't be read, for the chat that
/// runs without them.
pub fn unread_defaults(defaults: &Map<String, Value>) -> Option<String> {
    let bad: Vec<String> = WORKSPACE_CAPS
        .iter()
        .filter(|(key, ..)| stored(defaults.get(*key)).is_err())
        .map(|(key, label, _)| format!("{label} ({key})"))
        .collect();
    (!bad.is_empty()).then(|| {
        format!(
            "{} can't be read, so this chat runs without it. Set it again in the workspace's settings.",
            bad.join(", ")
        )
    })
}

/// The caps in a limits file that can't be read.
pub fn unread_limits(limits: &Value) -> Vec<&'static str> {
    LIMIT_CAPS
        .into_iter()
        .filter(|key| stored(limits.get(*key)).is_err())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_cap_reads_as_typed_or_not_at_all() {
        assert_eq!(parse(" 2.50 ", false), Ok(Some(2.5)));
        assert_eq!(parse("1e3", true), Ok(Some(1000.)));
        assert_eq!(parse("", true), Ok(None));
        assert_eq!(parse("0", false), Ok(None));
        for bad in [
            "0,50", "2,50", "$5", "1,000", "-5", "NaN", "Infinity", "1e400", "five",
        ] {
            assert!(parse(bad, false).is_err(), "{bad}");
            assert!(parse(bad, true).is_err(), "{bad}");
        }
        assert!(parse("0.5", true).is_err());
        assert!(parse("2.7", true).is_err());
    }

    #[test]
    fn stored_caps_are_numbers_or_their_text() {
        assert_eq!(stored(Some(&json!("5"))), Ok(Some(5.)));
        assert_eq!(stored(Some(&json!(0))), Ok(Some(0.)));
        assert_eq!(stored(Some(&Value::Null)), Ok(None));
        for bad in [json!("x"), json!(-1), json!(true), json!([8])] {
            assert_eq!(stored(Some(&bad)), Err(NotAnAmount), "{bad}");
        }
    }

    #[test]
    fn a_save_is_checked_for_what_it_changes() {
        let keys = |had: Value, next: Value| -> Vec<&str> {
            defaults_problems(Some(&had), Some(&next))
                .into_iter()
                .map(|(k, _)| k)
                .collect()
        };
        let bad = json!({"maxTurns": 0, "maxBudgetUsd": "5", "taskBudgetTokens": 0.5,
                         "sandboxNetworkAllowedDomains": "abc"});
        assert_eq!(
            keys(json!({}), bad.clone()),
            [
                "maxBudgetUsd",
                "taskBudgetTokens",
                "maxTurns",
                "sandboxNetworkAllowedDomains"
            ]
        );
        assert!(keys(bad.clone(), bad).is_empty());
        let good = json!({"maxTurns": 3, "maxBudgetUsd": 0.5, "taskBudgetTokens": null,
                          "sandboxNetworkAllowedDomains": ["a.b"]});
        assert!(keys(json!({}), good).is_empty());
    }
}
