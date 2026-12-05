//! Replays `tests/fixtures/managed_model_policy_golden.json`, recorded by
//! `rust/scripts/managed-model-policy-golden.mjs` from the real TS
//! `lib/server/managed-model-policy.ts`, the real SDK `matchDeniedModels()`
//! and the real `GET /api/sessions/:id/model` handler (R14j, main's
//! 07366b56, SDK 0.3.323):
//! * `matcher`: `models::match_denied_models` must give the SDK's `denied`
//!   for every recorded model against each entry list.
//! * `managed`: `models::match_managed_denied_models` (no list, an empty one,
//!   no models).
//! * `policy`: `resolveManagedModelPolicy` over a recorded `resolveSettings`
//!   answer. Rust's managed source and `didNotLoad` come from
//!   `managed_settings` (pinned by `managed_settings_golden.rs`), so this
//!   replays the part after them: the policy as `JSON.stringify` writes it
//!   (`didNotLoad` `false` or the kinds) and the warning line. A
//!   `resolveSettings` that throws has no Rust counterpart; its defaults
//!   are what no managed source and no unloaded kind give.
//! * `route`: the handler's body for each policy (an SDK list without the
//!   `fable` alias, or one that covers it), through
//!   `models::session_model_list`, which the Rust route answers with, and
//!   its warning lines.

use std::path::Path;

use claudius_agent::js;
use claudius_core::managed_settings::{self, ManagedModelPolicy};
use claudius_core::models;
use serde_json::{Map, Value, json};

fn fixture() -> Value {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/managed_model_policy_golden.json"),
    )
    .unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect()
}

/// A recorded `didNotLoad` (`false`, absent, or the kinds) as the Rust field.
fn kinds(v: Option<&Value>) -> Vec<&'static str> {
    match v {
        None | Some(Value::Bool(false)) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|k| match k.as_str() {
                Some("profile") => "profile",
                Some("registry") => "registry",
                Some("file") => "file",
                other => panic!("unknown didNotLoad kind {other:?}"),
            })
            .collect(),
        Some(other) => panic!("unexpected didNotLoad {other}"),
    }
}

/// The policy as `JSON.stringify` writes the TS object: `deniedModels` only
/// when set, then `availableModelsMatch`, then `didNotLoad`.
fn policy_json(p: &ManagedModelPolicy) -> Value {
    let mut m = Map::new();
    if let Some(denied) = &p.denied_models {
        m.insert("deniedModels".into(), json!(denied));
    }
    m.insert(
        "availableModelsMatch".into(),
        json!(p.available_models_match),
    );
    let did_not_load = if p.did_not_load.is_empty() {
        json!(false)
    } else {
        json!(p.did_not_load)
    };
    m.insert("didNotLoad".into(), did_not_load);
    Value::Object(m)
}

fn warnings(p: &ManagedModelPolicy) -> Value {
    json!(p.did_not_load_warning().into_iter().collect::<Vec<_>>())
}

fn policy_of(
    settings: Option<&Map<String, Value>>,
    did_not_load: Vec<&'static str>,
) -> ManagedModelPolicy {
    ManagedModelPolicy {
        did_not_load,
        ..managed_settings::model_policy_from(settings)
    }
}

#[test]
fn matcher_matches_the_sdk() {
    let f = fixture();
    let model_names = strings(&f["models"]);
    let model_refs: Vec<&str> = model_names.iter().map(String::as_str).collect();
    let lists = f["matcher"].as_array().unwrap();
    assert!(model_refs.len() >= 110, "fixture lost models");
    assert!(lists.len() >= 170, "fixture lost entry lists");
    let mut failures = Vec::new();
    let mut hits = 0;
    for case in lists {
        let denied = strings(&case["deniedModels"]);
        let got = models::match_denied_models(&model_refs, &denied);
        let want = case["denied"].as_str().unwrap();
        assert_eq!(want.len(), model_refs.len());
        for ((model, got), want) in model_refs.iter().zip(&got).zip(want.chars()) {
            hits += usize::from(want == '1');
            if *got != (want == '1') {
                failures.push(format!("{denied:?} vs {model:?}: got {got}, want {want}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    // Enough positives that a matcher answering `false` everywhere fails.
    assert!(hits >= 500, "only {hits} denied pairs");
}

#[test]
fn managed_wrapper_matches_the_ts() {
    let f = fixture();
    let cases = f["managed"].as_array().unwrap();
    assert!(cases.len() >= 5, "fixture lost managed cases");
    for case in cases {
        let names = strings(&case["models"]);
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let denied = case.get("deniedModels").map(strings);
        let got = models::match_managed_denied_models(&refs, denied.as_deref());
        assert_eq!(json!(got), case["got"], "{case}");
    }
}

#[test]
fn policy_matches_the_ts() {
    let f = fixture();
    let cases = f["policy"].as_array().unwrap();
    assert!(cases.len() >= 8, "fixture lost policy cases");
    let mut warned = 0;
    for case in cases {
        let resolved = &case["resolved"];
        let policy = if resolved.get("$throw").is_some() {
            policy_of(None, Vec::new())
        } else {
            let sources = resolved["sources"].as_array().unwrap();
            assert!(sources.len() <= 1 && sources.iter().all(|s| s["source"] == "managed"));
            let settings = sources.first().map(|s| s["settings"].as_object().unwrap());
            policy_of(settings, kinds(resolved["machinePolicy"].get("didNotLoad")))
        };
        let name = case["name"].as_str().unwrap();
        assert_eq!(
            js::stringify(&policy_json(&policy)),
            js::stringify(&case["policy"]),
            "{name} policy"
        );
        assert_eq!(warnings(&policy), case["warns"], "{name} warns");
        warned += usize::from(policy.did_not_load_warning().is_some());
    }
    assert!(warned >= 5, "fixture lost the didNotLoad warnings");
}

#[test]
fn route_matches_the_ts() {
    let f = fixture();
    let cases = f["route"].as_array().unwrap();
    assert!(cases.len() >= 40, "fixture lost route cases");
    let mut failures = Vec::new();
    let mut sdk_only = 0;
    for case in cases {
        let mut settings = Map::new();
        for key in ["deniedModels", "availableModelsMatch"] {
            if let Some(v) = case.get(key) {
                settings.insert(key.into(), v.clone());
            }
        }
        let policy = policy_of(Some(&settings), kinds(case.get("didNotLoad")));
        let sdk = f["lists"][case["sdkModels"].as_str().unwrap()].clone();
        let got = models::session_model_list(Some(sdk), &policy, None).expect("a list");
        let body = js::stringify(&json!({"models": got}));
        assert_eq!(case["got"]["status"], 200, "{case}");
        if body != case["got"]["body"].as_str().unwrap() {
            failures.push(format!(
                "{case}:\n    got  {body}\n    want {}",
                case["got"]["body"]
            ));
        }
        if warnings(&policy) != case["warns"] {
            failures.push(format!("{case}: warns {}", warnings(&policy)));
        }
        // Hidden by the SDK's matcher alone.
        let local = managed_settings::is_model_denied_by_managed(
            "fable",
            policy.denied_models.as_deref(),
            policy.available_models_match,
        );
        sdk_only += usize::from(
            case["sdkModels"] == "plain" && !local && !body.contains(r#""value":"fable""#),
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(
        sdk_only >= 8,
        "fixture lost the SDK-only denials ({sdk_only})"
    );
}

/// `managed_settings::model_policy`: one reading gives the resolved source's
/// policy and `machinePolicy.didNotLoad` together, as the SDK's one
/// `resolveSettings()` call does. A drop-in that doesn't parse leaves the
/// file tier unloaded, though the main file still applies.
#[test]
fn model_policy_carries_did_not_load_with_the_source() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("managed-settings.json"),
        r#"{"deniedModels": ["fable[1m]", 7], "availableModelsMatch": "exact"}"#,
    )
    .unwrap();
    let os = managed_settings::OsPolicy::default();
    let clean =
        managed_settings::model_policy(&os, &managed_settings::file_tier(&os, dir.path(), None));
    assert_eq!(
        js::stringify(&policy_json(&clean)),
        r#"{"deniedModels":["fable[1m]"],"availableModelsMatch":"exact","didNotLoad":false}"#
    );
    std::fs::create_dir(dir.path().join("managed-settings.d")).unwrap();
    std::fs::write(dir.path().join("managed-settings.d/bad.json"), "{").unwrap();
    let unanswered = managed_settings::OsPolicy {
        hklm_read: Some(managed_settings::RegRead::Unanswered.outcome()),
        ..managed_settings::OsPolicy::default()
    };
    let file = managed_settings::file_tier(&unanswered, dir.path(), None);
    let policy = managed_settings::model_policy(&unanswered, &file);
    assert_eq!(
        js::stringify(&policy_json(&policy)),
        r#"{"deniedModels":["fable[1m]"],"availableModelsMatch":"exact","didNotLoad":["registry","file"]}"#
    );
    assert_eq!(
        warnings(&policy),
        json!([
            "[managed-model-policy] machine policy source(s) did not load (registry, file); managed deniedModels may be incomplete"
        ])
    );
    // The SDK's matcher alone hides the alias: the local check knows no tags.
    let plain = json!([{"value": "default"}]);
    let got = models::session_model_list(Some(plain), &policy, None).unwrap();
    assert_eq!(got, [json!({"value": "default"})]);
}
