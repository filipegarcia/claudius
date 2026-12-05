//! Replays `tests/fixtures/status_advisor_golden.json` (recorded from the
//! real TS by `rust/scripts/status-advisor-golden.mjs`) through the model
//! picker's advisor and "More models" ports: `lib/shared/advisor.ts`'s
//! family matching, custom check, Fable detection, option list, pairing
//! table and pretty names, and ModelPicker.tsx's two sections as drawn.

use claudius_client::shared::pretty_model_name;
use claudius_status::advisor::{self, AdvisorBadge};
use claudius_status::more::{self, Probe, ProbeResult};
use claudius_status::picker::ModelInfo;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/status_advisor_golden.json");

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

fn opt_str(v: &Value) -> Option<&str> {
    v.as_str()
}

fn models_of(v: &Value) -> Option<Vec<ModelInfo>> {
    v.as_array()
        .map(|a| a.iter().filter_map(ModelInfo::parse).collect())
}

/// The fixture's indexed lists (`advisorLists`, `moreLists`).
fn lists(name: &str) -> Vec<Option<Vec<ModelInfo>>> {
    cases(name).iter().map(|(_, out)| models_of(out)).collect()
}

#[test]
fn advisor_family_matches_the_ts() {
    for (args, out) in cases("advisorFamily") {
        assert_eq!(
            json!(advisor::advisor_family(opt_str(&args[0]))),
            out,
            "{args:?}"
        );
    }
}

#[test]
fn is_custom_advisor_matches_the_ts() {
    for (args, out) in cases("isCustomAdvisor") {
        assert_eq!(
            json!(advisor::is_custom_advisor(opt_str(&args[0]))),
            out,
            "{args:?}"
        );
    }
}

#[test]
fn has_fable_model_matches_the_ts() {
    for (args, out) in cases("hasFableModel") {
        let models = models_of(&args[0]);
        assert_eq!(
            json!(advisor::has_fable_model(models.as_deref())),
            out,
            "{args:?}"
        );
    }
}

#[test]
fn advisor_options_match_the_ts() {
    for (args, out) in cases("advisorOptions") {
        let rows: Vec<Value> = advisor::advisor_options(args[0].as_bool().unwrap())
            .iter()
            .map(|o| json!({ "value": o.value, "label": o.label, "recommended": o.recommended }))
            .collect();
        // The TS rows leave `recommended` out when it isn't set.
        let want: Vec<Value> = out
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                json!({
                    "value": o["value"],
                    "label": o["label"],
                    "recommended": o["recommended"].as_bool().unwrap_or(false),
                })
            })
            .collect();
        assert_eq!(rows, want, "{args:?}");
    }
}

#[test]
fn the_advisor_copy_matches_the_ts() {
    let (_, out) = cases("advisorCopy").remove(0);
    assert_eq!(
        out,
        json!({
            "header": advisor::ADVISOR_HEADER,
            "paragraph": advisor::ADVISOR_PARAGRAPH,
            "recommended": advisor::ADVISOR_RECOMMENDED,
            "learnMoreLabel": advisor::ADVISOR_LEARN_MORE_LABEL,
            "learnMoreUrl": advisor::ADVISOR_LEARN_MORE_URL,
            "perSessionNote": advisor::ADVISOR_PER_SESSION_NOTE,
        })
    );
}

#[test]
fn advisor_pairing_rejected_matches_the_ts() {
    for (args, out) in cases("advisorPairingRejected") {
        assert_eq!(
            json!(advisor::advisor_pairing_rejected(
                opt_str(&args[0]),
                opt_str(&args[1])
            )),
            out,
            "{args:?}"
        );
    }
}

#[test]
fn pretty_model_name_matches_the_ts() {
    for (args, out) in cases("prettyModelName") {
        assert_eq!(json!(pretty_model_name(opt_str(&args[0]))), out, "{args:?}");
    }
}

#[test]
fn the_advisor_section_matches_the_ts() {
    let lists = lists("advisorLists");
    for (args, out) in cases("advisorSection") {
        let models = &lists[args[0].as_u64().unwrap() as usize];
        let s = advisor::advisor_section(models.as_deref(), opt_str(&args[1]), opt_str(&args[2]));
        let rows: Vec<Value> = s
            .rows
            .iter()
            .map(|r| {
                json!({
                    "value": r.value,
                    "label": r.label,
                    "current": r.current,
                    "title": r.title,
                    "badge": match &r.badge {
                        Some(AdvisorBadge::Rejected(t)) => json!(t),
                        Some(AdvisorBadge::Recommended) => json!("recommended"),
                        None => Value::Null,
                    },
                })
            })
            .collect();
        assert_eq!(
            json!({ "rows": rows, "custom": s.custom, "warning": s.warning }),
            out,
            "{args:?}"
        );
    }
}

#[test]
fn the_more_models_section_matches_the_ts() {
    let lists = lists("moreLists");
    let probes: Vec<Probe> = cases("moreProbes")
        .iter()
        .map(|(_, p)| Probe {
            expanded: p["moreExpanded"].as_bool().unwrap(),
            results: p["probeResults"]
                .as_array()
                .map(|a| a.iter().filter_map(ProbeResult::parse).collect()),
            error: p["probeError"].as_str().map(str::to_owned),
        })
        .collect();
    for (args, out) in cases("moreSection") {
        let models = &lists[args[0].as_u64().unwrap() as usize];
        let probe = &probes[args[1].as_u64().unwrap() as usize];
        let got = more::more_section(models.as_deref(), probe, opt_str(&args[2])).map(|s| {
            json!({
                "expanded": s.expanded,
                "probing": s.probing,
                "error": s.error,
                "rows": s.rows.map(|rows| rows
                    .iter()
                    .map(|r| json!({
                        "value": r.value,
                        "label": r.label,
                        "ok": r.ok,
                        "current": r.current,
                        "title": r.title,
                        "error": r.error,
                    }))
                    .collect::<Vec<_>>()),
            })
        });
        assert_eq!(json!(got), out, "{args:?}");
    }
}
