//! `settings_check` against what the settings parser of SDK 0.3.358 answers:
//! the fixture marks (`x`) each value for which it gives up the file.

use claudius_core::settings_check::{file_problem, introduced, notice, problems};
use serde_json::{Map, Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/settings_check.json")).unwrap()
}

fn wrap(path: &str, v: &Value) -> Map<String, Value> {
    let whole = path.rsplit('.').fold(v.clone(), |acc, k| json!({ k: acc }));
    whole.as_object().unwrap().clone()
}

/// Groups whose contents the table leaves to Claude Code: no form writes
/// them.
const PASSED: [&str; 10] = [
    "allowedChannelPlugins",
    "allowedMarketplaces",
    "blockedMarketplaces",
    "sandbox.credentials.awsPairs",
    "sandbox.credentials.envVars",
    "sandbox.credentials.files",
    "sandbox.ripgrep",
    "spinnerVerbs",
    "sshConfigs",
    "strictKnownMarketplaces",
];

#[test]
fn it_answers_as_the_parser_does() {
    let f = fixture();
    let samples = f["samples"].as_array().unwrap();
    let mut wrong = Vec::new();
    for (path, marks) in f["table"].as_object().unwrap() {
        for (v, mark) in samples.iter().zip(marks.as_str().unwrap().chars()) {
            let found = !problems(&wrap(path, v)).is_empty();
            let passed = !found && PASSED.contains(&path.as_str());
            if found != (mark == 'x') && !passed {
                wrong.push(format!("{path} = {v}: found {found}"));
            }
        }
    }
    let events = f["events"].as_array().unwrap();
    for (list, group) in [("hooks", false), ("groups", true)] {
        for row in f[list].as_array().unwrap() {
            for (event, mark) in events.iter().zip(row[1].as_str().unwrap().chars()) {
                let g = if group {
                    row[0].clone()
                } else {
                    json!({"hooks": [row[0]]})
                };
                let s = json!({"hooks": {event.as_str().unwrap(): [g]}});
                let found = !problems(s.as_object().unwrap()).is_empty();
                if found != (mark == 'x') {
                    wrong.push(format!("{event} {}: found {found}", row[0]));
                }
            }
        }
    }
    for row in f["whole"].as_array().unwrap() {
        let found = !problems(row[0].as_object().unwrap()).is_empty();
        if Value::Bool(found) != row[1] {
            wrong.push(format!("{}: found {found}", row[0]));
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn only_what_a_save_brings_in_counts() {
    let m = |v: Value| v.as_object().unwrap().clone();
    let old = m(json!({"cleanupPeriodDays": 0, "verbose": true}));
    assert!(introduced(&old, &m(json!({"cleanupPeriodDays": 0, "verbose": false}))).is_empty());
    assert!(introduced(&old, &m(json!({"verbose": "x", "cleanupPeriodDays": 7}))).len() == 1);
    assert!(introduced(&old, &m(json!({"cleanupPeriodDays": -1}))).len() == 1);
    // A hook that moved up is no new one.
    let bad = json!({"hooks": [{"type": "command"}]});
    let good = json!({"hooks": [{"type": "command", "command": "x"}]});
    let two = m(json!({"hooks": {"PreToolUse": [good, bad]}}));
    assert!(introduced(&two, &m(json!({"hooks": {"PreToolUse": [bad]}}))).is_empty());
}

#[test]
fn a_file_says_what_is_wrong_and_quotes_nothing() {
    assert_eq!(file_problem(" \n"), None);
    assert_eq!(file_problem(r#"{"cleanupPeriodDays": 30}"#), None);
    assert_eq!(
        file_problem(r#"{"cleanupPeriodDays": 0}"#).as_deref(),
        Some("cleanupPeriodDays must be a whole number of 1 or more")
    );
    let broken = file_problem("{\n  \"env\": {\"KEY\": marker-value}\n}").unwrap();
    assert!(broken.starts_with("isn't valid JSON (line 2"), "{broken}");
    assert!(!broken.contains("marker"));
    assert!(file_problem("[]").is_some());
}

#[test]
fn a_chat_names_each_file_once() {
    assert_eq!(notice(&json!({"settings": {}})), None);
    assert_eq!(notice(&json!({"errors": []})), None);
    let text = notice(&json!({"errors": [
        {"file": "/w/a.json", "path": "x.y", "message": "no"},
        {"file": "/w/a.json", "path": "z", "message": "nor this"},
        {"file": "/w/b.json", "path": "", "message": "whole"},
    ]}));
    assert_eq!(
        text.as_deref(),
        Some(
            "Claude Code found a problem in /w/a.json: x.y: no\nClaude Code found a problem in /w/b.json: whole"
        )
    );
}
