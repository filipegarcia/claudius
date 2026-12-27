//! `lib/shared/prompt-caching-env.ts` (CC 2.1.354): "Added a dismissible
//! warning when DISABLE_PROMPT_CACHING or a per-model variable such as
//! DISABLE_PROMPT_CACHING_OPUS turns prompt caching off". The engine reads
//! `DISABLE_PROMPT_CACHING` (every model) and one variable per model family;
//! a value counts when it is 1 / true / yes / on (any case, trimmed), so
//! `=0` doesn't warn. The /doctor `prompt-caching` row reads it.

use std::collections::HashMap;

use claudius_agent::js;
use serde_json::{Map, Value};

/// `PROMPT_CACHING_FAMILY_VARS`: `(key, family)`, in the TS order.
pub const PROMPT_CACHING_FAMILY_VARS: [(&str, &str); 5] = [
    ("DISABLE_PROMPT_CACHING_OPUS", "Opus"),
    ("DISABLE_PROMPT_CACHING_SONNET", "Sonnet"),
    ("DISABLE_PROMPT_CACHING_HAIKU", "Haiku"),
    ("DISABLE_PROMPT_CACHING_FABLE", "Fable"),
    ("DISABLE_PROMPT_CACHING_MYTHOS", "Mythos"),
];

/// `PromptCachingOff`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptCachingOff {
    /// `DISABLE_PROMPT_CACHING` is set: caching is off for every model.
    pub all: bool,
    /// The per-family variables that are set, as `(key, family)`.
    pub families: Vec<(&'static str, &'static str)>,
}

fn truthy(v: Option<&str>) -> bool {
    let v = v.map(str::to_lowercase).unwrap_or_default();
    ["1", "true", "yes", "on"].contains(&js::trim(&v))
}

/// `promptCachingOff(env)`: which kill switches `env` sets, or `None` when
/// none are.
pub fn prompt_caching_off(env: &HashMap<String, String>) -> Option<PromptCachingOff> {
    off_by(|key| Ok(truthy(env.get(key).map(String::as_str))))
        .unwrap_or_else(|never: std::convert::Infallible| match never {})
}

/// `promptCachingOff(await engineEnv())`: `engineEnv()` spreads the user
/// settings' `env` object over `process.env` without checking its values,
/// so a key `user_env` holds wins, `null` reads as unset, and any other
/// non-string throws in `(v ?? "").toLowerCase()`: `Err` is that TypeError
/// (the /doctor GET's empty 500).
pub fn prompt_caching_off_engine(
    process_env: &HashMap<String, String>,
    user_env: &Map<String, Value>,
) -> Result<Option<PromptCachingOff>, String> {
    off_by(|key| match user_env.get(key) {
        None => Ok(truthy(process_env.get(key).map(String::as_str))),
        Some(Value::Null) => Ok(false),
        Some(Value::String(s)) => Ok(truthy(Some(s))),
        Some(_) => Err("TypeError: (v ?? \"\").toLowerCase is not a function".to_owned()),
    })
}

/// The kill switches by `set(key)`, read in the TS order (the shared
/// switch, then each family) so the first throw is the TS's.
fn off_by<E>(mut set: impl FnMut(&str) -> Result<bool, E>) -> Result<Option<PromptCachingOff>, E> {
    let all = set("DISABLE_PROMPT_CACHING")?;
    let mut families = Vec::new();
    for (key, family) in PROMPT_CACHING_FAMILY_VARS {
        if set(key)? {
            families.push((key, family));
        }
    }
    if !all && families.is_empty() {
        return Ok(None);
    }
    Ok(Some(PromptCachingOff { all, families }))
}

/// `a`, `a and b`, `a, b and c`.
fn list(xs: &[&str]) -> String {
    match xs {
        [] => String::new(),
        [x] => (*x).to_owned(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// `promptCachingOffDetail(off)`: the /doctor row's detail.
pub fn prompt_caching_off_detail(off: &PromptCachingOff) -> String {
    let cost = "caching off increases token cost and latency";
    if off.all {
        let extra = if off.families.is_empty() {
            String::new()
        } else {
            let keys: Vec<&str> = off.families.iter().map(|(k, _)| *k).collect();
            format!(" ({} also set)", keys.join(", "))
        };
        return format!(
            "DISABLE_PROMPT_CACHING is set{extra} \u{2014} prompt caching is off for every model; {cost}. Unset it to turn caching back on."
        );
    }
    let keys: Vec<&str> = off.families.iter().map(|(k, _)| *k).collect();
    let names: Vec<&str> = off.families.iter().map(|(_, f)| *f).collect();
    let one = keys.len() == 1;
    format!(
        "{} {} set \u{2014} prompt caching is off for {} models; {cost}. Unset {} to turn caching back on.",
        list(&keys),
        if one { "is" } else { "are" },
        list(&names),
        if one { "it" } else { "them" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    /// `engineEnv()` spreads the user settings' `env` unchecked: its keys
    /// win, `null` is unset, a non-string throws.
    #[test]
    fn engine_env_values_from_user_settings() {
        let user = |v: Value| v.as_object().unwrap().clone();
        let proc = env(&[
            ("DISABLE_PROMPT_CACHING", "1"),
            ("DISABLE_PROMPT_CACHING_OPUS", "1"),
        ]);
        assert_eq!(
            prompt_caching_off_engine(
                &proc,
                &user(serde_json::json!({"DISABLE_PROMPT_CACHING": null}))
            ),
            Ok(Some(PromptCachingOff {
                all: false,
                families: vec![("DISABLE_PROMPT_CACHING_OPUS", "Opus")]
            }))
        );
        assert_eq!(
            prompt_caching_off_engine(
                &env(&[]),
                &user(serde_json::json!({"DISABLE_PROMPT_CACHING_FABLE": " Yes ", "OTHER": 1}))
            ),
            Ok(Some(PromptCachingOff {
                all: false,
                families: vec![("DISABLE_PROMPT_CACHING_FABLE", "Fable")]
            }))
        );
        assert_eq!(
            prompt_caching_off_engine(
                &proc,
                &user(
                    serde_json::json!({"DISABLE_PROMPT_CACHING_OPUS": "0", "DISABLE_PROMPT_CACHING": "no"})
                )
            ),
            Ok(None)
        );
        for bad in [
            serde_json::json!(1),
            serde_json::json!(true),
            serde_json::json!({}),
            serde_json::json!([]),
        ] {
            assert!(
                prompt_caching_off_engine(
                    &env(&[]),
                    &user(serde_json::json!({"DISABLE_PROMPT_CACHING_MYTHOS": bad}))
                )
                .is_err()
            );
        }
    }

    /// tests/unit/cc-parity-2.1.354-prompt-caching-env.test.ts
    #[test]
    fn kill_switches_and_details() {
        assert_eq!(prompt_caching_off(&env(&[])), None);
        assert_eq!(
            prompt_caching_off(&env(&[
                ("DISABLE_PROMPT_CACHING", "0"),
                ("DISABLE_PROMPT_CACHING_OPUS", "false")
            ])),
            None
        );
        let all = prompt_caching_off(&env(&[("DISABLE_PROMPT_CACHING", " TRUE ")])).unwrap();
        assert_eq!(
            prompt_caching_off_detail(&all),
            "DISABLE_PROMPT_CACHING is set \u{2014} prompt caching is off for every model; caching off increases token cost and latency. Unset it to turn caching back on."
        );
        let both = prompt_caching_off(&env(&[
            ("DISABLE_PROMPT_CACHING", "1"),
            ("DISABLE_PROMPT_CACHING_HAIKU", "yes"),
            ("DISABLE_PROMPT_CACHING_OPUS", "on"),
        ]))
        .unwrap();
        assert_eq!(
            prompt_caching_off_detail(&both),
            "DISABLE_PROMPT_CACHING is set (DISABLE_PROMPT_CACHING_OPUS, DISABLE_PROMPT_CACHING_HAIKU also set) \u{2014} prompt caching is off for every model; caching off increases token cost and latency. Unset it to turn caching back on."
        );
        let one = prompt_caching_off(&env(&[("DISABLE_PROMPT_CACHING_OPUS", "1")])).unwrap();
        assert_eq!(
            prompt_caching_off_detail(&one),
            "DISABLE_PROMPT_CACHING_OPUS is set \u{2014} prompt caching is off for Opus models; caching off increases token cost and latency. Unset it to turn caching back on."
        );
        let three = prompt_caching_off(&env(&[
            ("DISABLE_PROMPT_CACHING_MYTHOS", "1"),
            ("DISABLE_PROMPT_CACHING_SONNET", "1"),
            ("DISABLE_PROMPT_CACHING_FABLE", "1"),
        ]))
        .unwrap();
        assert_eq!(
            prompt_caching_off_detail(&three),
            "DISABLE_PROMPT_CACHING_SONNET, DISABLE_PROMPT_CACHING_FABLE and DISABLE_PROMPT_CACHING_MYTHOS are set \u{2014} prompt caching is off for Sonnet, Fable and Mythos models; caching off increases token cost and latency. Unset them to turn caching back on."
        );
    }
}
