//! The TS unit tests of the helpers the Settings page's catalog fields use,
//! ported case for case: `tests/unit/auto-compact-window.test.ts`,
//! `advisor-picker-state.test.ts`, `attribution-setting.test.ts`,
//! `cc-parity-2.1.299-settings-string-list.test.ts` and
//! `settings-catalog-keys.test.ts`.

use claudius_settings::advisor::{
    ADVISOR_FABLE_VALUE, ADVISOR_OPUS_55_VALUE, AdvisorPickerState, advisor_picker_state,
};
use claudius_settings::auto_compact::{
    Parsed, Warning, input_warning, is_out_of_range, parse_input, read_per_model, set_model_window,
};
use claudius_settings::catalog::{
    AttributionState, SDK_SETTINGS_CATALOG, attribution_field_state, string_list_setting_value,
};
use serde_json::{Value, json};

fn set(v: Value) -> Parsed {
    Parsed::Set(v)
}

// ---- auto-compact-window.test.ts ------------------------------------------

#[test]
fn parse_blank_removes() {
    assert_eq!(parse_input("", true), Parsed::Remove);
    assert_eq!(parse_input("   ", true), Parsed::Remove);
}

#[test]
fn parse_auto_in_any_case_sets_auto() {
    assert_eq!(parse_input("auto", true), set(json!("auto")));
    assert_eq!(parse_input("AUTO", true), set(json!("auto")));
}

#[test]
fn parse_numeric_sets_a_number() {
    assert_eq!(parse_input("200000", true), set(json!(200000)));
}

#[test]
fn parse_non_numeric_non_auto_is_ignored() {
    assert_eq!(parse_input("au", true), Parsed::Ignore);
    assert_eq!(parse_input("abc", true), Parsed::Ignore);
}

#[test]
fn k_scales_by_a_thousand_in_any_case_with_an_optional_space() {
    assert_eq!(parse_input("200k", true), set(json!(200_000)));
    assert_eq!(parse_input("200K", true), set(json!(200_000)));
    assert_eq!(parse_input(" 150 k ", true), set(json!(150_000)));
}

#[test]
fn m_scales_by_a_million_with_decimals() {
    assert_eq!(parse_input("1M", true), set(json!(1_000_000)));
    assert_eq!(parse_input("0.5m", true), set(json!(500_000)));
    assert_eq!(parse_input("1.5M", true), set(json!(1_500_000)));
}

#[test]
fn unknown_and_bare_suffixes_are_ignored() {
    assert_eq!(parse_input("200g", true), Parsed::Ignore);
    assert_eq!(parse_input("k", true), Parsed::Ignore);
    assert_eq!(parse_input("200kk", true), Parsed::Ignore);
}

#[test]
fn allow_auto_false_ignores_auto() {
    assert_eq!(parse_input("auto", false), Parsed::Ignore);
    assert_eq!(parse_input("300k", false), set(json!(300_000)));
}

#[test]
fn no_warning_for_blank_auto_and_in_range() {
    for raw in ["", "auto", "200k", "1M"] {
        assert_eq!(input_warning(raw, true, false), None, "{raw}");
    }
}

#[test]
fn warns_ignored_for_text_that_does_not_parse() {
    assert_eq!(input_warning("abc", true, false), Some(Warning::Ignored));
    assert_eq!(input_warning("auto", false, false), Some(Warning::Ignored));
}

#[test]
fn warns_out_of_range_outside_100k_to_1m() {
    assert_eq!(input_warning("50k", true, false), Some(Warning::OutOfRange));
    assert_eq!(input_warning("2M", true, false), Some(Warning::OutOfRange));
}

#[test]
fn a_per_model_window_has_a_floor_only() {
    assert_eq!(input_warning("2M", true, true), None);
    assert_eq!(input_warning("50k", true, true), Some(Warning::OutOfRange));
    assert!(!is_out_of_range(Some(&json!(2_000_000)), true));
    assert!(is_out_of_range(Some(&json!(50_000)), true));
}

#[test]
fn the_top_level_window_keeps_its_ceiling() {
    assert_eq!(input_warning("2M", false, false), Some(Warning::OutOfRange));
}

#[test]
fn in_range_is_fine_and_out_of_range_warns() {
    for v in [100000, 500000, 1000000] {
        assert!(!is_out_of_range(Some(&json!(v)), false), "{v}");
    }
    for v in [50000, 2000000] {
        assert!(is_out_of_range(Some(&json!(v)), false), "{v}");
    }
    assert!(!is_out_of_range(Some(&json!("auto")), false));
    assert!(!is_out_of_range(None, false));
}

#[test]
fn read_per_model_lists_only_models_with_a_window() {
    let ms = json!({
        "claude-opus-4-8": { "autoCompactWindow": 200000, "effortLevel": "high" },
        "claude-sonnet-4-5": { "effortLevel": "medium" },
        "claude-haiku-4-5": { "autoCompactWindow": "auto" },
    });
    assert_eq!(
        read_per_model(Some(&ms)),
        vec![
            ("claude-opus-4-8".to_owned(), json!(200000)),
            ("claude-haiku-4-5".to_owned(), json!("auto")),
        ]
    );
    assert!(read_per_model(None).is_empty());
    assert!(read_per_model(Some(&Value::Null)).is_empty());
}

#[test]
fn set_model_window_keeps_sibling_fields() {
    let ms = json!({ "claude-opus-4-8": { "effortLevel": "high" } });
    assert_eq!(
        set_model_window(Some(&ms), "claude-opus-4-8", Some(json!(300000))),
        Some(json!({ "claude-opus-4-8": { "effortLevel": "high", "autoCompactWindow": 300000 } }))
    );
    // The input isn't changed.
    assert_eq!(ms, json!({ "claude-opus-4-8": { "effortLevel": "high" } }));
}

#[test]
fn set_model_window_adds_a_new_model() {
    assert_eq!(
        set_model_window(None, "claude-opus-4-8", Some(json!("auto"))),
        Some(json!({ "claude-opus-4-8": { "autoCompactWindow": "auto" } }))
    );
}

#[test]
fn removing_the_window_keeps_a_model_with_siblings() {
    let ms = json!({ "claude-opus-4-8": { "effortLevel": "high", "autoCompactWindow": 300000 } });
    assert_eq!(
        set_model_window(Some(&ms), "claude-opus-4-8", None),
        Some(json!({ "claude-opus-4-8": { "effortLevel": "high" } }))
    );
}

#[test]
fn removing_the_last_field_drops_the_model_then_the_map() {
    let ms = json!({ "claude-opus-4-8": { "autoCompactWindow": 300000 } });
    assert_eq!(set_model_window(Some(&ms), "claude-opus-4-8", None), None);
}

// ---- advisor-picker-state.test.ts -------------------------------------------

fn state(
    current: Option<&'static str>,
    include_fable: bool,
    unavailable: Option<&'static str>,
) -> AdvisorPickerState {
    AdvisorPickerState {
        current,
        include_fable,
        unavailable,
    }
}

#[test]
fn saved_fable_with_an_authoritative_list_without_it_opens_on_no_advisor() {
    assert_eq!(
        advisor_picker_state(Some(&json!(ADVISOR_FABLE_VALUE)), false, true),
        state(None, false, Some("Fable 5"))
    );
}

#[test]
fn saved_fable_with_an_authoritative_list_with_it_stays_checked() {
    assert_eq!(
        advisor_picker_state(Some(&json!(ADVISOR_FABLE_VALUE)), true, true),
        state(Some(ADVISOR_FABLE_VALUE), true, None)
    );
}

#[test]
fn saved_fable_without_an_authoritative_list_stays_checked() {
    assert_eq!(
        advisor_picker_state(Some(&json!(ADVISOR_FABLE_VALUE)), false, false),
        state(Some(ADVISOR_FABLE_VALUE), true, None)
    );
}

#[test]
fn a_non_fable_advisor_is_never_flagged() {
    assert_eq!(
        advisor_picker_state(Some(&json!(ADVISOR_OPUS_55_VALUE)), false, true),
        state(Some(ADVISOR_OPUS_55_VALUE), false, None)
    );
}

#[test]
fn fable_access_adds_the_fable_row() {
    assert_eq!(
        advisor_picker_state(Some(&json!(ADVISOR_OPUS_55_VALUE)), true, true),
        state(Some(ADVISOR_OPUS_55_VALUE), true, None)
    );
}

#[test]
fn an_unset_advisor_is_no_advisor_without_a_note() {
    assert_eq!(
        advisor_picker_state(None, false, true),
        state(None, false, None)
    );
}

#[test]
fn custom_and_alias_values_normalize_to_none() {
    for raw in ["claude-haiku-4-5", "fable", "claude-fable-5-1"] {
        assert_eq!(
            advisor_picker_state(Some(&json!(raw)), false, true),
            state(None, false, None),
            "{raw}"
        );
    }
}

// ---- attribution-setting.test.ts --------------------------------------------

#[test]
fn attribution_states() {
    assert_eq!(
        attribution_field_state(Some(&json!(false))),
        AttributionState::Hidden
    );
    for v in [
        json!({ "commit": "" }),
        json!({ "pr": "x", "sessionUrl": false }),
        json!({}),
    ] {
        assert_eq!(
            attribution_field_state(Some(&v)),
            AttributionState::Custom,
            "{v}"
        );
    }
    assert_eq!(
        attribution_field_state(Some(&json!(true))),
        AttributionState::Default
    );
    assert_eq!(attribution_field_state(None), AttributionState::Default);
    for v in [Value::Null, json!("false"), json!(0)] {
        assert_eq!(
            attribution_field_state(Some(&v)),
            AttributionState::Default,
            "{v}"
        );
    }
}

// ---- cc-parity-2.1.299-settings-string-list.test.ts ---------------------------

#[test]
fn a_plain_string_is_a_one_item_list() {
    assert_eq!(
        string_list_setting_value(Some(&json!("filesystem"))),
        ["filesystem"]
    );
}

#[test]
fn arrays_pass_through() {
    assert_eq!(
        string_list_setting_value(Some(&json!(["a", "b"]))),
        ["a", "b"]
    );
    assert!(string_list_setting_value(Some(&json!([]))).is_empty());
}

#[test]
fn blank_strings_and_non_lists_read_as_empty() {
    assert!(string_list_setting_value(None).is_empty());
    for v in [
        Value::Null,
        json!(""),
        json!("   "),
        json!(3),
        json!(true),
        json!({ "a": 1 }),
    ] {
        assert!(string_list_setting_value(Some(&v)).is_empty(), "{v}");
    }
}

// ---- settings-catalog-keys.test.ts ----------------------------------------------

#[test]
fn the_catalog_lists_each_key_once() {
    let keys: Vec<&str> = SDK_SETTINGS_CATALOG.iter().map(|m| m.key).collect();
    assert!(keys.len() > 50);
    let dupes: Vec<&str> = keys
        .iter()
        .enumerate()
        .filter(|(i, k)| keys.iter().position(|x| x == *k) != Some(*i))
        .map(|(_, k)| *k)
        .collect();
    assert!(dupes.is_empty(), "{dupes:?}");
}

#[test]
fn idle_compaction_lives_under_context_and_compaction() {
    let m = SDK_SETTINGS_CATALOG
        .iter()
        .find(|m| m.key == "idleCompaction")
        .expect("idleCompaction");
    assert_eq!(m.section, "Context & compaction");
    assert_eq!(m.ty, claudius_settings::catalog::CatalogType::Boolean);
}
