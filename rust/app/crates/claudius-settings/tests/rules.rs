//! The Settings page's pure rules (U29, U33's Settings half): the search
//! filter, the SDK catalog's field rules, what a save sends, the import's
//! progress, and the advisor and auto-compact fields. Each expectation is
//! the TS's (`app/settings/page.tsx`, `lib/shared/*`).

use claudius_core::settings_patch::SettingsPatch;
use claudius_settings::Scope;
use claudius_settings::advisor::{
    ADVISOR_FABLE_VALUE, ADVISOR_OPUS_VALUE, advisor_options, advisor_picker_state, custom_advisor,
    has_fable_model, normalize_advisor_choice, read_models_probe,
};
use claudius_settings::auto_compact::{
    Parsed, Warning, description, input_warning, is_out_of_range, locale_int, parse_input,
    read_per_model, set_model_window, warning_text,
};
use claudius_settings::catalog::{
    AttributionState, BoolChoice, CatalogType, NumberEdit, SDK_SETTINGS_CATALOG,
    attribution_field_state, attribution_value, catalog_sections, enum_current, enum_value,
    is_catalog_key, is_other_key, model_picker_value, model_pricing_value, number_edit,
    number_text, other_entries, pricing_multiplier_warning, string_list_setting_value,
    string_list_text, string_list_value, string_text, string_value, update_key,
};
use claudius_settings::import::{
    ImportDecision, ImportPause, ImportProgress, counts_line, log_line,
};
use claudius_settings::save::{Baselines, SavePlan, parse_raw, plan_save};
use claudius_settings::search::visibility;
use serde_json::{Map, Value, json};

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().cloned().expect("an object")
}

fn keys(v: &Value) -> Vec<String> {
    v.as_object().expect("an object").keys().cloned().collect()
}

// ---- search -------------------------------------------------------------

#[test]
fn an_empty_query_shows_every_section_and_no_banner() {
    let v = visibility("   ", false, true);
    assert_eq!(v.q, "");
    assert!(v.editor && v.theme && v.previews && v.chat_size && v.link_target);
    assert!(v.updater && v.shortcuts && v.rate_limit && v.context && v.resume_summary);
    assert!(v.goal_banner && v.backup && v.file_permissions && v.worktree);
    assert!(v.layout);
    // The Layout section answers a search for where the tabs dock.
    assert!(visibility("tab placement", false, true).layout);
    assert!(!visibility("tab placement", false, true).goal_banner);
    assert!(v.model_ui.model && v.model_ui.cli_theme && v.model_ui.output_style);
    assert!(v.model_ui.status_line);
    assert!(v.memory.auto_memory && v.memory.auto_dream);
    assert!(v.memory.auto_memory_directory && v.memory.claude_md_excludes);
    assert!(v.chat && v.env && v.plugins && v.other);
    assert_eq!(v.catalog, catalog_sections());
    assert!(!v.filtered());
    assert!(!v.no_matches());
}

#[test]
fn the_query_is_trimmed_and_case_folded() {
    let v = visibility("  BACKUP ", false, true);
    assert_eq!(v.q, "backup");
    assert!(v.backup);
    assert!(!v.editor && !v.theme && !v.updater && !v.env && !v.other);
    assert!(!v.model_ui.any() && !v.memory.any());
    assert!(v.filtered());
    assert!(!v.no_matches());
}

#[test]
fn a_query_that_matches_nothing_says_so() {
    let v = visibility("zzzz", false, true);
    assert!(!v.any_match());
    assert!(v.no_matches());
    assert!(!v.filtered());
    assert!(v.catalog.is_empty());
}

#[test]
fn raw_json_mode_ignores_the_query() {
    let v = visibility("zzzz", true, true);
    assert_eq!(v.q, "");
    assert!(v.any_match());
    assert!(!v.no_matches() && !v.filtered());
}

#[test]
fn the_desktop_only_cards_need_the_desktop() {
    let web = visibility("", false, false);
    assert!(!web.link_target && !web.file_permissions);
    assert!(web.editor);
    let desktop = visibility("hyperlink", false, true);
    assert!(desktop.link_target);
    assert!(!visibility("hyperlink", false, false).link_target);
}

#[test]
fn model_and_ui_match_row_by_row_unless_the_title_matches() {
    let v = visibility("output style", false, true);
    assert_eq!(
        (
            v.model_ui.model,
            v.model_ui.cli_theme,
            v.model_ui.output_style,
            v.model_ui.status_line
        ),
        (false, false, true, false)
    );
    let v = visibility("refresh interval", false, true);
    assert!(v.model_ui.status_line && !v.model_ui.model);
    // "startup" is in the section's own keywords: every row shows.
    let v = visibility("startup", false, true);
    assert!(v.model_ui.model && v.model_ui.cli_theme && v.model_ui.output_style);
    assert!(v.model_ui.status_line);
}

#[test]
fn memory_matches_row_by_row_unless_the_title_matches() {
    let v = visibility("dream", false, true);
    assert_eq!(
        (
            v.memory.auto_memory,
            v.memory.auto_dream,
            v.memory.auto_memory_directory,
            v.memory.claude_md_excludes
        ),
        (false, true, false, false)
    );
    let v = visibility("globs", false, true);
    assert!(v.memory.claude_md_excludes && !v.memory.auto_memory);
    let v = visibility("Memory", false, true);
    assert!(v.memory.auto_memory && v.memory.auto_dream);
    assert!(v.memory.auto_memory_directory && v.memory.claude_md_excludes);
}

#[test]
fn a_catalog_section_named_by_the_query_keeps_every_field() {
    let all = catalog_sections();
    let git = &all
        .iter()
        .find(|(s, _)| *s == "Git")
        .expect("a Git section")
        .1;
    let v = visibility("git", false, true);
    let shown = &v
        .catalog
        .iter()
        .find(|(s, _)| *s == "Git")
        .expect("Git shows")
        .1;
    assert_eq!(shown, git);
}

#[test]
fn a_catalog_query_keeps_only_the_fields_it_matches() {
    let v = visibility("EFFORTLEVEL", false, true);
    assert!(!v.catalog.is_empty());
    for (section, metas) in &v.catalog {
        assert!(!metas.is_empty(), "{section} shows with no field");
        for m in metas {
            let hay = format!("{} {}", m.key, m.desc).to_lowercase();
            assert!(hay.contains("effortlevel"), "{} doesn't match", m.key);
        }
    }
    let effort = v
        .catalog
        .iter()
        .find(|(s, _)| *s == "Thinking & effort")
        .expect("Thinking & effort shows");
    assert!(effort.1.iter().any(|m| m.key == "effortLevel"));
    assert!(v.filtered());
}

// ---- catalog ------------------------------------------------------------

#[test]
fn the_catalog_sections_follow_the_ts_order() {
    let sections: Vec<&str> = catalog_sections().into_iter().map(|(s, _)| s).collect();
    assert_eq!(
        sections,
        [
            "Model & behavior",
            "Cost & pricing",
            "Thinking & effort",
            "Context & compaction",
            "Storage & sessions",
            "Files",
            "Git",
            "MCP",
            "Plugins",
            "Skills",
            "Permissions",
            "Collaboration",
            "Dialogs & messaging",
            "Shell",
            "Display",
            "Authentication",
        ]
    );
    let total: usize = catalog_sections().iter().map(|(_, m)| m.len()).sum();
    assert_eq!(total, SDK_SETTINGS_CATALOG.len());
}

#[test]
fn every_catalog_key_is_listed_once() {
    let mut keys: Vec<&str> = SDK_SETTINGS_CATALOG.iter().map(|m| m.key).collect();
    keys.sort_unstable();
    let before = keys.len();
    keys.dedup();
    assert_eq!(keys.len(), before);
    for m in &SDK_SETTINGS_CATALOG {
        assert!(is_catalog_key(m.key));
        assert_eq!(
            m.ty == CatalogType::Enum,
            !m.options.is_empty(),
            "{}",
            m.key
        );
    }
    assert!(!is_catalog_key("model"));
}

#[test]
fn other_lists_what_no_section_edits_in_js_key_order() {
    let draft = json!({
        "zeta": 1,
        "2": "two",
        "model": "opus",
        "effortLevel": "high",
        "alpha": true,
        "attribution": false,
    });
    let keys: Vec<String> = other_entries(&draft).into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["2", "zeta", "alpha"]);
    assert!(is_other_key("attribution", &json!({ "commit": "x" })));
    assert!(!is_other_key("attribution", &json!(false)));
    assert!(other_entries(&json!([1])).is_empty());
}

#[test]
fn an_update_sets_in_place_or_removes() {
    let s = json!({ "a": 1, "b": 2, "c": 3 });
    let next = update_key(&s, "b", Some(json!(9))).expect("an object");
    assert_eq!(keys(&next), ["a", "b", "c"]);
    assert_eq!(next["b"], 9);
    let next = update_key(&s, "d", Some(json!(4))).expect("an object");
    assert_eq!(keys(&next), ["a", "b", "c", "d"]);
    let next = update_key(&s, "a", None).expect("an object");
    assert_eq!(keys(&next), ["b", "c"]);
    assert_eq!(update_key(&json!(null), "a", None), None);
}

#[test]
fn a_boolean_field_reads_and_writes_three_ways() {
    assert_eq!(BoolChoice::of(Some(&json!(true))), BoolChoice::On);
    assert_eq!(BoolChoice::of(Some(&json!(false))), BoolChoice::Off);
    assert_eq!(BoolChoice::of(Some(&json!("true"))), BoolChoice::Default);
    assert_eq!(BoolChoice::of(None), BoolChoice::Default);
    let labels: Vec<&str> = BoolChoice::ALL.iter().map(|c| c.label()).collect();
    assert_eq!(labels, ["Default", "On (true)", "Off (false)"]);
    assert_eq!(BoolChoice::Default.value(), None);
    assert_eq!(BoolChoice::On.value(), Some(json!(true)));
    assert_eq!(BoolChoice::Off.value(), Some(json!(false)));
}

#[test]
fn an_enum_field_reads_a_string_and_blank_removes() {
    assert_eq!(enum_current(Some(&json!("high"))), Some("high"));
    assert_eq!(enum_current(Some(&json!(3))), None);
    assert_eq!(enum_value(Some("low")), Some(json!("low")));
    assert_eq!(enum_value(Some("")), None);
    assert_eq!(enum_value(None), None);
}

#[test]
fn a_number_field_removes_on_blank_and_ignores_junk() {
    assert_eq!(number_edit(""), NumberEdit::Remove);
    assert_eq!(number_edit("   "), NumberEdit::Remove);
    assert_eq!(number_edit("abc"), NumberEdit::Ignore);
    assert_eq!(number_edit("Infinity"), NumberEdit::Ignore);
    assert_eq!(number_edit("1e3"), NumberEdit::Set(json!(1000)));
    assert_eq!(number_edit(" 1.50 "), NumberEdit::Set(json!(1.5)));
    assert_eq!(number_edit("-2"), NumberEdit::Set(json!(-2)));
    assert_eq!(number_text(Some(&json!(1.5))), "1.5");
    assert_eq!(number_text(Some(&json!(30))), "30");
    assert_eq!(number_text(Some(&json!("30"))), "");
    assert_eq!(number_text(None), "");
}

#[test]
fn a_string_list_field_splits_on_commas() {
    assert_eq!(
        string_list_value(" a, b,, c ,"),
        Some(json!(["a", "b", "c"]))
    );
    assert_eq!(string_list_value(" , ,"), None);
    assert_eq!(string_list_setting_value(Some(&json!("x"))), ["x"]);
    assert!(string_list_setting_value(Some(&json!("  "))).is_empty());
    assert_eq!(
        string_list_setting_value(Some(&json!([1, "b"]))),
        ["1", "b"]
    );
    assert_eq!(string_list_text(Some(&json!(["a", "b"]))), "a, b");
    assert_eq!(string_list_text(None), "");
}

#[test]
fn a_string_field_removes_on_empty() {
    assert_eq!(string_value(""), None);
    assert_eq!(string_value(" "), Some(json!(" ")));
    assert_eq!(string_text(Some(&json!("x"))), "x");
    assert_eq!(string_text(Some(&json!(1))), "");
}

#[test]
fn attribution_hides_with_false_and_steps_aside_for_an_object() {
    assert_eq!(attribution_field_state(None), AttributionState::Default);
    assert_eq!(
        attribution_field_state(Some(&json!(true))),
        AttributionState::Default
    );
    assert_eq!(
        attribution_field_state(Some(&json!(false))),
        AttributionState::Hidden
    );
    assert_eq!(
        attribution_field_state(Some(&json!({ "commit": "" }))),
        AttributionState::Custom
    );
    // `typeof [] === "object"`: an array steps aside too.
    assert_eq!(
        attribution_field_state(Some(&json!(["x"]))),
        AttributionState::Custom
    );
    assert_eq!(attribution_value(true), Some(json!(false)));
    assert_eq!(attribution_value(false), None);
}

#[test]
fn the_model_picker_is_kept_while_it_says_something() {
    assert_eq!(model_picker_value(obj(json!({ "options": [] }))), None);
    assert_eq!(
        model_picker_value(obj(
            json!({ "options": [], "replaceBuiltInOptions": false })
        )),
        None
    );
    assert!(
        model_picker_value(obj(json!({ "options": [], "replaceBuiltInOptions": true }))).is_some()
    );
    assert!(model_picker_value(obj(json!({ "options": [{ "model": "x" }] }))).is_some());
}

#[test]
fn the_pricing_is_kept_while_it_has_a_rate_or_a_multiplier() {
    assert_eq!(model_pricing_value(obj(json!({}))), None);
    assert_eq!(model_pricing_value(obj(json!({ "rates": {} }))), None);
    assert!(model_pricing_value(obj(json!({ "discountMultiplier": 0.9 }))).is_some());
    assert!(model_pricing_value(obj(json!({ "rates": { "opus": {} } }))).is_some());
    assert_eq!(
        model_pricing_value(obj(json!({ "discountMultiplier": "0.9" }))),
        None
    );
}

#[test]
fn the_pricing_multiplier_warns_outside_its_range() {
    assert_eq!(pricing_multiplier_warning(Some(&json!(0.9))), None);
    assert_eq!(pricing_multiplier_warning(Some(&json!(10))), None);
    assert_eq!(pricing_multiplier_warning(None), None);
    assert_eq!(pricing_multiplier_warning(Some(&json!("12"))), None);
    assert_eq!(
        pricing_multiplier_warning(Some(&json!(0))).as_deref(),
        Some("0 or negative — ignored; the base cost is used unmultiplied.")
    );
    assert_eq!(
        pricing_multiplier_warning(Some(&json!(12))).as_deref(),
        Some("Effective: 10x — values above 10 clamp to it on the Cost page.")
    );
}

// ---- saves ----------------------------------------------------------------

#[test]
fn a_save_sends_only_what_changed() {
    let baseline = json!({ "a": 1, "b": { "x": 1 }, "c": 3 });
    let next = json!({ "d": 4, "a": 1, "b": { "x": 2 } });
    let SavePlan::Patch(patch) = plan_save(&baseline, &next) else {
        panic!("a patch");
    };
    assert_eq!(
        patch,
        SettingsPatch {
            set: obj(json!({ "d": 4, "b": { "x": 2 } })),
            unset: vec!["c".into()],
            base: None,
        }
    );
}

#[test]
fn an_unchanged_draft_sends_nothing() {
    let baseline = json!({ "a": 1, "b": [1, 2] });
    assert_eq!(plan_save(&baseline, &baseline.clone()), SavePlan::Nothing);
    // Key order alone isn't a change.
    let reordered = json!({ "b": [1, 2], "a": 1 });
    assert_eq!(plan_save(&baseline, &reordered), SavePlan::Nothing);
}

#[test]
fn a_non_object_baseline_reads_as_empty() {
    let SavePlan::Patch(patch) = plan_save(&json!(null), &json!({ "a": 1 })) else {
        panic!("a patch");
    };
    assert_eq!(patch.set, obj(json!({ "a": 1 })));
    assert!(patch.unset.is_empty());
}

#[test]
fn raw_json_must_be_an_object() {
    assert_eq!(parse_raw("{\"a\":1}"), Ok(json!({ "a": 1 })));
    for text in ["null", "[]", "[1]", "3", "\"x\"", "true"] {
        assert_eq!(
            parse_raw(text),
            Err("Settings must be a JSON object".to_owned()),
            "{text}"
        );
    }
    let bad = parse_raw("{").expect_err("not JSON");
    assert_ne!(bad, "Settings must be a JSON object");
    assert!(!bad.is_empty());
}

#[test]
fn a_baseline_is_seeded_by_a_read_and_kept_through_an_edit() {
    let mut b = Baselines::default();
    assert_eq!(b.get(Scope::User), None);
    // Never read: the whole draft is new.
    let SavePlan::Patch(p) = b.plan(Scope::User, &json!({ "a": 1 })) else {
        panic!("a patch");
    };
    assert_eq!(p.set, obj(json!({ "a": 1 })));

    // A dirty read with no baseline yet still seeds it.
    b.read(Scope::User, &json!({ "a": 1 }), true);
    assert_eq!(b.get(Scope::User), Some(&json!({ "a": 1 })));
    // A dirty read never re-seeds over an edit.
    b.read(Scope::User, &json!({ "a": 2 }), true);
    assert_eq!(b.get(Scope::User), Some(&json!({ "a": 1 })));
    // A clean read does.
    b.read(Scope::User, &json!({ "a": 2 }), false);
    assert_eq!(b.get(Scope::User), Some(&json!({ "a": 2 })));
    assert_eq!(b.plan(Scope::User, &json!({ "a": 2 })), SavePlan::Nothing);

    // A save makes the written document the next baseline.
    b.saved(Scope::User, &json!({ "a": 3 }));
    assert_eq!(b.plan(Scope::User, &json!({ "a": 3 })), SavePlan::Nothing);

    // Scopes keep their own baselines; forgetting one leaves the others.
    b.read(Scope::Project, &json!({ "p": 1 }), false);
    b.forget(Scope::Project);
    assert_eq!(b.get(Scope::Project), None);
    assert_eq!(b.get(Scope::User), Some(&json!({ "a": 3 })));
}

// ---- import ---------------------------------------------------------------

#[test]
fn a_paused_import_reads_its_hazard() {
    let v = json!({
        "importId": "imp_1",
        "state": "paused",
        "processed": 1,
        "total": 3,
        "pause": {
            "kind": "missing_root",
            "wsIndex": 1,
            "workspace": { "id": "wks_a1", "name": "claudius", "rootPath": "/old" },
        },
        "log": [{ "workspaceId": "wks_z9", "action": "created", "note": "" }],
    });
    let p = ImportProgress::read(&v).expect("a progress");
    assert_eq!(p.import_id(), "imp_1");
    assert_eq!(
        p.title(),
        (
            "Import paused — needs your input",
            Some("Imported 1 of 3 workspaces".to_owned())
        )
    );
    let ImportProgress::Paused { pause, .. } = &p else {
        panic!("paused");
    };
    assert_eq!(pause.ws_index(), 1);
    let ImportPause::MissingRoot { workspace, .. } = pause else {
        panic!("missing root");
    };
    assert_eq!(workspace.root_path, "/old");
    assert_eq!(p.log()[0].note, None);
    assert_eq!(log_line(&p.log()[0]), "wks_z9");
}

#[test]
fn each_pause_kind_reads() {
    let ws = json!({ "id": "w", "name": "n", "rootPath": "/r" });
    for (kind, want) in [
        ("not_a_directory", "not_a_directory"),
        ("id_collision", "id_collision"),
        ("path_collision", "path_collision"),
    ] {
        let v = json!({
            "importId": "i", "state": "paused", "processed": 0, "total": 1,
            "pause": { "kind": kind, "wsIndex": 0, "workspace": ws, "rootPath": "/r",
                       "incoming": ws, "existing": ws },
            "log": [],
        });
        let p = ImportProgress::read(&v).expect("a progress");
        let ImportProgress::Paused { pause, .. } = p else {
            panic!("paused");
        };
        let got = match pause {
            ImportPause::NotADirectory { root_path, .. } => {
                assert_eq!(root_path, "/r");
                "not_a_directory"
            }
            ImportPause::IdCollision { incoming, .. } => {
                assert_eq!(incoming.name, "n");
                "id_collision"
            }
            ImportPause::PathCollision { existing, .. } => {
                assert_eq!(existing.id, "w");
                "path_collision"
            }
            ImportPause::MissingRoot { .. } => "missing_root",
        };
        assert_eq!(got, want);
    }
}

#[test]
fn a_shape_the_dialog_cant_show_reads_as_none() {
    assert_eq!(ImportProgress::read(&json!({ "state": "running" })), None);
    assert_eq!(ImportProgress::read(&json!({ "importId": "i" })), None);
    assert_eq!(ImportProgress::read(&json!({ "state": "paused" })), None);
    assert_eq!(
        ImportProgress::read(&json!({ "state": "paused", "pause": { "kind": "other" } })),
        None
    );
}

#[test]
fn a_finished_import_counts_its_actions() {
    let v = json!({
        "importId": "i", "state": "done", "processed": 3, "total": 3,
        "log": [
            { "workspaceId": "a", "action": "created" },
            { "workspaceId": "b", "action": "healed", "note": "rootPath rewritten to /x" },
            { "workspaceId": "c", "action": "skipped" },
            { "workspaceId": "d", "action": "created" },
            { "workspaceId": "e", "action": "mystery" },
        ],
    });
    let p = ImportProgress::read(&v).expect("a progress");
    assert_eq!(
        p.title(),
        ("Import complete", Some("3 of 3 workspaces".to_owned()))
    );
    assert_eq!(
        counts_line(p.log()),
        "2 created · 0 updated · 1 healed · 0 renamed · 1 skipped"
    );
    assert_eq!(log_line(&p.log()[1]), "b — rootPath rewritten to /x");
}

#[test]
fn a_failed_import_has_no_subtitle() {
    let v = json!({ "importId": "i", "state": "error", "error": "bad bundle", "log": [] });
    let p = ImportProgress::read(&v).expect("a progress");
    assert_eq!(p.title(), ("Import failed", None));
    let ImportProgress::Error { error, .. } = p else {
        panic!("error");
    };
    assert_eq!(error, "bad bundle");
}

#[test]
fn decisions_serialize_as_resolve_reads_them() {
    let text = |d: ImportDecision| serde_json::to_string(&d.to_json()).expect("json");
    assert_eq!(
        text(ImportDecision::Heal {
            new_root_path: "/new".into()
        }),
        r#"{"kind":"heal","newRootPath":"/new"}"#
    );
    assert_eq!(text(ImportDecision::Skip), r#"{"kind":"skip"}"#);
    assert_eq!(text(ImportDecision::Overwrite), r#"{"kind":"overwrite"}"#);
    assert_eq!(
        text(ImportDecision::Rename {
            new_name: "B".into()
        }),
        r#"{"kind":"rename","newName":"B"}"#
    );
}

// ---- advisor --------------------------------------------------------------

#[test]
fn fable_sits_just_before_no_advisor() {
    let labels = |fable| {
        advisor_options(fable)
            .into_iter()
            .map(|o| o.label)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(false),
        ["Opus 5.5", "Opus 4.8", "Sonnet 5", "No advisor"]
    );
    assert_eq!(
        labels(true),
        ["Opus 5.5", "Opus 4.8", "Sonnet 5", "Fable 5", "No advisor"]
    );
    assert!(advisor_options(false)[0].recommended);
    assert_eq!(advisor_options(false)[3].value, None);
}

#[test]
fn only_the_blessed_ids_check_a_row() {
    assert_eq!(
        normalize_advisor_choice(Some(&json!(ADVISOR_OPUS_VALUE))),
        Some(ADVISOR_OPUS_VALUE)
    );
    assert_eq!(normalize_advisor_choice(Some(&json!("opus"))), None);
    assert_eq!(normalize_advisor_choice(Some(&json!(1))), None);
    assert_eq!(
        custom_advisor(Some(&json!("my-model"))),
        Some("my-model".into())
    );
    assert_eq!(custom_advisor(Some(&json!(""))), None);
    assert_eq!(custom_advisor(Some(&json!(ADVISOR_OPUS_VALUE))), None);
    assert_eq!(custom_advisor(Some(&json!(2))), None);
}

#[test]
fn fable_access_comes_from_a_live_model_list() {
    assert!(has_fable_model(Some(&json!([{ "value": "FABLE" }]))));
    assert!(has_fable_model(Some(
        &json!([{ "value": "x", "resolvedModel": "claude-fable-5" }])
    )));
    assert!(has_fable_model(Some(&json!([{ "value": "fable-mini" }]))));
    assert!(!has_fable_model(Some(&json!([{ "value": "fabled" }]))));
    assert!(!has_fable_model(Some(&json!({ "value": "fable" }))));
    let live = json!({ "source": "session", "models": [{ "value": "fable" }] });
    assert_eq!(read_models_probe(&live), (true, true));
    let cached = json!({ "source": "cache", "models": [{ "value": "fable" }] });
    assert_eq!(read_models_probe(&cached), (false, false));
}

#[test]
fn a_saved_fable_the_account_lacks_opens_on_no_advisor() {
    let fable = json!(ADVISOR_FABLE_VALUE);
    let s = advisor_picker_state(Some(&fable), false, true);
    assert_eq!(s.current, None);
    assert!(!s.include_fable);
    assert_eq!(s.unavailable, Some("Fable 5"));
    // Without a live list it stays checked.
    let s = advisor_picker_state(Some(&fable), false, false);
    assert_eq!(s.current, Some(ADVISOR_FABLE_VALUE));
    assert!(s.include_fable);
    assert_eq!(s.unavailable, None);
    let s = advisor_picker_state(Some(&json!(ADVISOR_OPUS_VALUE)), true, true);
    assert!(s.include_fable);
    assert_eq!(s.current, Some(ADVISOR_OPUS_VALUE));
}

// ---- autoCompactWindow ------------------------------------------------------

#[test]
fn a_window_reads_numbers_suffixes_and_auto() {
    assert_eq!(parse_input("", true), Parsed::Remove);
    assert_eq!(parse_input("   ", false), Parsed::Remove);
    assert_eq!(parse_input("Auto", true), Parsed::Set(json!("auto")));
    assert_eq!(parse_input("AUTO", false), Parsed::Ignore);
    assert_eq!(parse_input("200k", false), Parsed::Set(json!(200000)));
    assert_eq!(parse_input("200K", false), Parsed::Set(json!(200000)));
    assert_eq!(parse_input("1.5M", false), Parsed::Set(json!(1500000)));
    assert_eq!(parse_input("1m", false), Parsed::Set(json!(1000000)));
    assert_eq!(parse_input(".5k", false), Parsed::Set(json!(500)));
    assert_eq!(parse_input("2.5 k", false), Parsed::Set(json!(2500)));
    assert_eq!(parse_input(" 300000 ", false), Parsed::Set(json!(300000)));
    assert_eq!(parse_input("1e5", false), Parsed::Set(json!(100000)));
    // `Math.round`: 62.5 goes up (0.0625 is exact in binary).
    assert_eq!(parse_input("0.0625k", false), Parsed::Set(json!(63)));
    // The regex takes no sign before a suffixed number.
    for junk in ["k", "1.k", "abc", "1x", "-5k", "1.2.3k", "+1.5k", "-0.5k"] {
        assert_eq!(parse_input(junk, true), Parsed::Ignore, "{junk}");
    }
}

#[test]
fn a_window_warns_when_ignored_or_out_of_range() {
    assert_eq!(input_warning("", false, false), None);
    assert_eq!(input_warning("200k", false, false), None);
    assert_eq!(input_warning("abc", false, false), Some(Warning::Ignored));
    assert_eq!(input_warning("auto", false, false), Some(Warning::Ignored));
    assert_eq!(input_warning("auto", true, true), None);
    assert_eq!(
        input_warning("50k", false, false),
        Some(Warning::OutOfRange)
    );
    assert_eq!(input_warning("2M", false, false), Some(Warning::OutOfRange));
    // Per-model windows have a floor only.
    assert_eq!(input_warning("2M", true, true), None);
    assert_eq!(input_warning("50k", true, true), Some(Warning::OutOfRange));
    assert!(!is_out_of_range(None, false));
    assert!(!is_out_of_range(Some(&json!("auto")), false));
    assert!(is_out_of_range(Some(&json!(99999)), true));
    assert!(!is_out_of_range(Some(&json!(100000)), false));
    assert!(!is_out_of_range(Some(&json!(1000000)), false));
}

#[test]
fn per_model_windows_read_and_write_under_model_settings() {
    let ms = json!({
        "opus": { "autoCompactWindow": 300000, "other": 1 },
        "haiku": { "x": 1 },
        "sonnet": { "autoCompactWindow": "auto" },
    });
    assert_eq!(
        read_per_model(Some(&ms)),
        vec![
            ("opus".to_owned(), json!(300000)),
            ("sonnet".to_owned(), json!("auto"))
        ]
    );
    assert!(read_per_model(Some(&json!("x"))).is_empty());

    let next = set_model_window(Some(&ms), "opus", None).expect("still set");
    assert_eq!(next["opus"], json!({ "other": 1 }));
    let next = set_model_window(Some(&next), "sonnet", None).expect("still set");
    assert_eq!(keys(&next), ["opus", "haiku"]);
    let added = set_model_window(None, "m", Some(json!(200000))).expect("set");
    assert_eq!(added, json!({ "m": { "autoCompactWindow": 200000 } }));
    assert_eq!(set_model_window(Some(&added), "m", None), None);
}

#[test]
fn window_copy_matches_the_page() {
    assert_eq!(locale_int(100000.0), "100,000");
    assert_eq!(locale_int(999.0), "999");
    assert_eq!(locale_int(1000000.0), "1,000,000");
    assert_eq!(locale_int(-1234.0), "-1,234");
    assert!(description().contains("(100,000–1,000,000; k and M suffixes work"));
    assert_eq!(
        warning_text(Warning::Ignored, None, false),
        "Not a token count, so it's ignored. Use a number like 200000, 200k or 1M."
    );
    assert_eq!(
        warning_text(Warning::Ignored, Some(&json!("default")), false),
        "Not a token count, so it's ignored — the window stays at the default. Use a number like 200000, 200k or 1M."
    );
    assert_eq!(
        warning_text(Warning::Ignored, Some(&json!(50000)), false),
        "Not a token count, so it's ignored — the window stays 50,000. Use a number like 200000, 200k or 1M. That value is outside 100,000–1,000,000 — the engine may reject it."
    );
    assert_eq!(
        warning_text(Warning::Ignored, Some(&json!(50000)), true),
        "Not a token count, so it's ignored — the window stays 50,000. Use a number like 200000, 200k or 1M. That value is below 100,000 — the engine may reject it."
    );
    assert_eq!(
        warning_text(Warning::Ignored, Some(&json!("auto")), true),
        "Not a token count, so it's ignored — the window stays auto. Use a number like 200000, 200k or 1M."
    );
    assert_eq!(
        warning_text(Warning::OutOfRange, None, false),
        "Outside 100,000–1,000,000 — the engine may reject it."
    );
    assert_eq!(
        warning_text(Warning::OutOfRange, None, true),
        "Below 100,000 — the engine may reject it."
    );
}
