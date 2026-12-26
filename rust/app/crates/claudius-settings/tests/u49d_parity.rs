//! U49d Settings page parity tests:
//! 1. Precedence note when another settings file overrides a row (`94ee6dbc`, `c2ea9e4f`)
//! 2. Save-failure surfacing (`9d702232`)
//! 3. Auto-memory toggle inheriting lower scopes & writing `true`/`false` (`79f78294`, `8aec6e14`, `8e191344`)
//! 4. Warning on empty `modelPicker` replace & blank row cleanup (`16ad4d11`)
//! 5. SDK settings metadata updates (`c2ea9e4f`, `37ee888d`, `62872cfe`, `94609fb8`, `8bbc46c1`, `896aa6a3`)

use claudius_settings::Scope;
use claudius_settings::auto_memory::{
    auto_memory_value_for, effective_auto_memory, is_auto_memory_on,
};
use claudius_settings::catalog::{CatalogType, SDK_SETTINGS_CATALOG, catalog_sections};
use claudius_settings::data::{SaveFailure, file_for, read_save};
use claudius_settings::model_picker::{
    MODEL_PICKER_REPLACE_EMPTY_WARNING, ModelPickerOption, NormalizedModelPicker,
    curated_picker_options, drop_blank_model_picker_rows, is_replace_empty_for_editor,
    normalize_model_picker, replace_is_empty,
};
use claudius_settings::override_note::{
    MANAGED_ONLY_SETTING_KEYS, MERGED_SETTING_KEYS, ScopeSettings, SettingOverride,
    USER_SCOPE_WINS_SETTING_KEYS, default_scope_path, setting_overridden_by, setting_override_note,
};
use claudius_transport::Response;
use serde_json::json;

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: Default::default(),
        body: body.as_bytes().to_vec().into(),
    }
}

// ---- 1. Precedence note (94ee6dbc, c2ea9e4f) --------------------------------

#[test]
fn higher_precedence_scope_overrides_lower_scalar_key() {
    let user = json!({ "model": "sonnet" });
    let project = json!({ "model": "opus" });
    let local = json!({});
    let scopes = [
        ScopeSettings {
            scope: Scope::User,
            path: "/Users/me/.claude/settings.json",
            settings: &user,
        },
        ScopeSettings {
            scope: Scope::Project,
            path: "/repo/.claude/settings.json",
            settings: &project,
        },
        ScopeSettings {
            scope: Scope::Local,
            path: "/repo/.claude/settings.local.json",
            settings: &local,
        },
    ];

    let o = setting_overridden_by("model", Scope::User, &scopes).expect("project overrides user");
    assert_eq!(o.scope, Scope::Project);
    assert_eq!(
        setting_override_note(&o),
        "Project (.claude/settings.json) takes precedence"
    );
    assert_eq!(
        setting_overridden_by("model", Scope::Project, &scopes),
        None
    );
    assert_eq!(setting_overridden_by("model", Scope::Local, &scopes), None);
}

#[test]
fn local_beats_project_and_empty_string_counts_as_scalar() {
    let user = json!({ "attributionProject": "claude_proj_1" });
    let project = json!({ "attributionProject": "claude_proj_2" });
    let local = json!({ "attributionProject": "" });
    let scopes = [
        ScopeSettings {
            scope: Scope::User,
            path: "/Users/me/.claude/settings.json",
            settings: &user,
        },
        ScopeSettings {
            scope: Scope::Project,
            path: "/repo/.claude/settings.json",
            settings: &project,
        },
        ScopeSettings {
            scope: Scope::Local,
            path: "/repo/.claude/settings.local.json",
            settings: &local,
        },
    ];

    let o = setting_overridden_by("attributionProject", Scope::User, &scopes).expect("local wins");
    assert_eq!(o.scope, Scope::Local);
    assert_eq!(
        setting_override_note(&o),
        "Local (.claude/settings.local.json) takes precedence"
    );
    let o_proj =
        setting_overridden_by("attributionProject", Scope::Project, &scopes).expect("local wins");
    assert_eq!(o_proj.scope, Scope::Local);
}

#[test]
fn objects_arrays_merged_user_wins_and_managed_only_keys_are_skipped() {
    let user = json!({});
    let local = json!({
        "attribution": { "commit": "" },
        "claudeMdExcludes": ["*.md"],
        "permissions": "x",
        "advisorModel": "opus",
        "promptSuggestionEnabled": false,
        "sessionRecapEnabled": false,
        "feedbackSurveyRate": 0.1,
        "forceLoginGatewayUrl": "https://gw.example",
        "disableWindowsBashCommandSplit": true,
    });
    let scopes = [
        ScopeSettings {
            scope: Scope::User,
            path: "/Users/me/.claude/settings.json",
            settings: &user,
        },
        ScopeSettings {
            scope: Scope::Local,
            path: "/repo/.claude/settings.local.json",
            settings: &local,
        },
    ];

    // Non-scalar values don't override.
    assert_eq!(
        setting_overridden_by("attribution", Scope::User, &scopes),
        None
    );
    assert_eq!(
        setting_overridden_by("claudeMdExcludes", Scope::User, &scopes),
        None
    );

    // Merged, user-wins, and managed-only keys are skipped.
    for key in MERGED_SETTING_KEYS
        .iter()
        .chain(USER_SCOPE_WINS_SETTING_KEYS.iter())
        .chain(MANAGED_ONLY_SETTING_KEYS.iter())
    {
        assert_eq!(
            setting_overridden_by(key, Scope::User, &scopes),
            None,
            "key {key} should not show an override note"
        );
    }
    assert!(MANAGED_ONLY_SETTING_KEYS.contains(&"disableWindowsBashCommandSplit"));
}

#[test]
fn override_note_formats_unix_windows_and_bare_paths() {
    assert_eq!(
        setting_override_note(&SettingOverride {
            scope: Scope::Project,
            path: "/work/app/.claude/settings.json".into(),
        }),
        "Project (.claude/settings.json) takes precedence"
    );
    assert_eq!(
        setting_override_note(&SettingOverride {
            scope: Scope::Local,
            path: r"C:\work\app\.claude\settings.local.json".into(),
        }),
        r"Local (.claude\settings.local.json) takes precedence"
    );
    assert_eq!(
        setting_override_note(&SettingOverride {
            scope: Scope::Local,
            path: "custom.json".into(),
        }),
        "Local (custom.json) takes precedence"
    );
    assert_eq!(
        default_scope_path(Scope::Project, "/repo"),
        "/repo/.claude/settings.json"
    );
    assert_eq!(
        default_scope_path(Scope::Local, "/repo"),
        "/repo/.claude/settings.local.json"
    );
}

// ---- 2. Save-failure surfacing (9d702232) -----------------------------------

#[test]
fn read_save_returns_server_error_or_status_fallback() {
    assert_eq!(read_save(&res(200, r#"{"ok":true}"#)), Ok(()));
    assert_eq!(
        read_save(&res(
            500,
            r#"{"error":"Not saved: couldn't write /repo/.claude/settings.json (EACCES)."}"#
        )),
        Err(SaveFailure::Route(
            "Not saved: couldn't write /repo/.claude/settings.json (EACCES).".into()
        ))
    );
    // U21p13: `settingsRequestFailedMessage(fileFor(scope), { status })`.
    let empty = read_save(&res(500, r#"{"error":""}"#)).unwrap_err();
    assert_eq!(empty, SaveFailure::Status(500));
    assert_eq!(
        empty.message("/repo/.claude/settings.json"),
        "Not saved: couldn't update /repo/.claude/settings.json (HTTP 500)."
    );
    let gateway = read_save(&res(502, "bad gateway")).unwrap_err();
    assert_eq!(
        gateway.message(&file_for(Scope::User, None)),
        "Not saved: couldn't update the user settings file (HTTP 502)."
    );
}

#[test]
fn transport_save_error_names_file_or_scope_fallback() {
    assert_eq!(
        SaveFailure::Unreachable("connection refused".into()).message(&file_for(
            Scope::Project,
            Some("/repo/.claude/settings.json")
        )),
        "Not saved: couldn't reach Claudius to update /repo/.claude/settings.json (connection refused)."
    );
    assert_eq!(
        SaveFailure::Unreachable("offline".into()).message(&file_for(Scope::Local, None)),
        "Not saved: couldn't reach Claudius to update the local settings file (offline)."
    );
    // `fileFor`'s `??`: a reported path is named even when empty.
    assert_eq!(
        SaveFailure::Unreachable("timeout".into()).message(&file_for(Scope::User, Some(""))),
        "Not saved: couldn't reach Claudius to update  (timeout)."
    );
}

// ---- 3. Auto-memory toggle (79f78294, 8aec6e14, 8e191344) -------------------

#[test]
fn auto_memory_absent_is_on_and_false_is_off() {
    assert!(is_auto_memory_on(None));
    assert!(is_auto_memory_on(Some(&json!(true))));
    assert!(is_auto_memory_on(Some(&json!("false"))));
    assert!(!is_auto_memory_on(Some(&json!(false))));
}

#[test]
fn auto_memory_value_for_writes_true_only_to_override_inherited_false() {
    // Unchecking always writes explicit `false`.
    assert_eq!(auto_memory_value_for(false, true), Some(json!(false)));
    assert_eq!(auto_memory_value_for(false, false), Some(json!(false)));
    // Checking when inherited is already on drops the key (no redundant `true`).
    assert_eq!(auto_memory_value_for(true, true), None);
    // Checking when inherited is false writes `true` to override the lower file.
    assert_eq!(auto_memory_value_for(true, false), Some(json!(true)));
}

#[test]
fn effective_auto_memory_inherits_from_nearest_lower_scope() {
    let user_off = json!({ "autoMemoryEnabled": false });
    let user_empty = json!({});
    let project_on = json!({ "autoMemoryEnabled": true });
    let project_empty = json!({});
    let local_empty = json!({});

    // User off -> Project (absent) inherits off, Local (absent) inherits off.
    let scopes = [
        (Scope::User, &user_off),
        (Scope::Project, &project_empty),
        (Scope::Local, &local_empty),
    ];
    assert!(!effective_auto_memory(
        Scope::User,
        &scopes,
        Some(&json!(false))
    ));
    assert!(effective_auto_memory(Scope::User, &scopes, None));
    assert!(!effective_auto_memory(Scope::Project, &scopes, None));
    assert!(!effective_auto_memory(Scope::Local, &scopes, None));
    // Draft boolean on Local overrides inherited false.
    assert!(effective_auto_memory(
        Scope::Local,
        &scopes,
        Some(&json!(true))
    ));

    // User off, Project on -> Local (absent) inherits Project's true.
    let scopes_proj_on = [
        (Scope::User, &user_off),
        (Scope::Project, &project_on),
        (Scope::Local, &local_empty),
    ];
    assert!(effective_auto_memory(Scope::Local, &scopes_proj_on, None));

    // All absent -> defaults to on.
    let scopes_empty = [
        (Scope::User, &user_empty),
        (Scope::Project, &project_empty),
        (Scope::Local, &local_empty),
    ];
    assert!(effective_auto_memory(Scope::Local, &scopes_empty, None));
}

// ---- 4. modelPicker replace warning & cleanup (16ad4d11) --------------------

#[test]
fn legacy_empty_model_picker_replace_stays_noop_while_non_blank_replaces() {
    // Legacy `{mode: "replace"}` with no entries or only blank ids -> append (no-op).
    let empty_replace = normalize_model_picker(Some(&json!({ "mode": "replace" })));
    assert_eq!(empty_replace, NormalizedModelPicker::default());
    assert!(!replace_is_empty(&empty_replace));

    let blank_replace = normalize_model_picker(Some(&json!({
        "mode": "replace",
        "entries": [{ "id": "   ", "label": "Blank" }]
    })));
    assert!(!blank_replace.replace_built_in_options);
    assert_eq!(blank_replace.options.len(), 1);
    assert!(curated_picker_options(&blank_replace).is_empty());

    // Legacy replace with a real model id -> replaces built-in lineup.
    let real_replace = normalize_model_picker(Some(&json!({
        "mode": "replace",
        "entries": [{ "id": "opusplan", "label": "Opus Plan" }]
    })));
    assert!(real_replace.replace_built_in_options);
    assert_eq!(
        real_replace.options,
        vec![ModelPickerOption {
            model: "opusplan".into(),
            label: Some("Opus Plan".into()),
            description: None,
            behaves_as: None,
        }]
    );
    assert!(!replace_is_empty(&real_replace));
}

#[test]
fn sdk_model_picker_replace_empty_warning_and_blank_row_cleanup() {
    let sdk_empty_replace = json!({
        "options": [{ "model": "  " }],
        "replaceBuiltInOptions": true,
    });
    let norm = normalize_model_picker(Some(&sdk_empty_replace));
    assert!(norm.replace_built_in_options);
    assert!(replace_is_empty(&norm));
    assert!(is_replace_empty_for_editor(Some(&sdk_empty_replace)));
    assert!(MODEL_PICKER_REPLACE_EMPTY_WARNING.contains("leaves only Default in /model"));

    // Legacy editor draft with mode=replace and no non-blank entries also warns in editor.
    assert!(is_replace_empty_for_editor(Some(&json!({
        "mode": "replace",
        "entries": []
    }))));
    assert!(is_replace_empty_for_editor(Some(&json!({
        "mode": "replace",
        "entries": [{ "id": "" }]
    }))));
    assert!(!is_replace_empty_for_editor(Some(&json!({
        "mode": "replace",
        "entries": [{ "id": "opus" }]
    }))));
    assert!(!is_replace_empty_for_editor(Some(&json!({
        "mode": "append",
        "entries": []
    }))));

    // Save-time cleanup: drops blank SDK rows, keeps replace flag even if options becomes empty.
    let cleaned = drop_blank_model_picker_rows(&json!({
        "model": "opus",
        "modelPicker": {
            "options": [{ "model": "" }, { "model": "opusplan" }, { "model": "   " }],
            "replaceBuiltInOptions": true
        }
    }));
    assert_eq!(
        cleaned,
        json!({
            "model": "opus",
            "modelPicker": {
                "options": [{ "model": "opusplan" }],
                "replaceBuiltInOptions": true
            }
        })
    );

    // Append mode with only blank rows removes `modelPicker` entirely.
    let removed = drop_blank_model_picker_rows(&json!({
        "model": "opus",
        "modelPicker": { "options": [{ "model": "" }] }
    }));
    assert_eq!(removed, json!({ "model": "opus" }));

    // Replace mode with only blank rows keeps `replaceBuiltInOptions: true` with empty options.
    let kept_replace = drop_blank_model_picker_rows(&json!({
        "modelPicker": { "options": [{ "model": "" }], "replaceBuiltInOptions": true }
    }));
    assert_eq!(
        kept_replace,
        json!({ "modelPicker": { "options": [], "replaceBuiltInOptions": true } })
    );

    // Legacy `{mode, entries}` is left untouched by save-time cleanup.
    let legacy = json!({ "modelPicker": { "mode": "append", "entries": [{ "id": "" }] } });
    assert_eq!(drop_blank_model_picker_rows(&legacy), legacy);
}

#[test]
fn normalize_model_picker_handles_junk_and_preserves_sdk_fields() {
    assert_eq!(
        normalize_model_picker(None),
        NormalizedModelPicker::default()
    );
    assert_eq!(
        normalize_model_picker(Some(&json!("not-an-object"))),
        NormalizedModelPicker::default()
    );
    assert_eq!(
        normalize_model_picker(Some(&json!([1, 2]))),
        NormalizedModelPicker::default()
    );
    let sdk = normalize_model_picker(Some(&json!({
        "options": [
            null,
            { "model": 123 },
            { "model": "opus", "label": "Opus", "description": "Fast", "behavesAs": "claude-opus-4-8" }
        ],
        "replaceBuiltInOptions": false
    })));
    assert!(!sdk.replace_built_in_options);
    assert_eq!(
        sdk.options,
        vec![ModelPickerOption {
            model: "opus".into(),
            label: Some("Opus".into()),
            description: Some("Fast".into()),
            behaves_as: Some("claude-opus-4-8".into()),
        }]
    );
}

// ---- 5. SDK settings metadata updates ---------------------------------------

fn find_meta(key: &str) -> &'static claudius_settings::catalog::SettingMeta {
    SDK_SETTINGS_CATALOG
        .iter()
        .find(|m| m.key == key)
        .unwrap_or_else(|| panic!("missing catalog entry for {key}"))
}

#[test]
fn sdk_catalog_metadata_matches_u49d_commits() {
    // c2ea9e4f: disableWindowsBashCommandSplit managed-only caveat.
    let win_split = find_meta("disableWindowsBashCommandSplit");
    assert!(
        win_split
            .desc
            .contains("Only honored from managed settings")
    );

    // 37ee888d: idleCompaction description includes expired prompt cache on resume.
    let idle = find_meta("idleCompaction");
    assert!(idle.desc.contains("prompt cache has expired"));

    // 62872cfe: lockedEffortLevel (no "max" option), customHeadersHelper, dialogExpiry.
    let locked = find_meta("lockedEffortLevel");
    assert_eq!(locked.ty, CatalogType::Enum);
    assert_eq!(locked.section, "Thinking & effort");
    assert_eq!(locked.options, &["low", "medium", "high", "xhigh"]);
    assert!(
        locked
            .desc
            .contains("Effort level that people cannot change")
    );

    let headers = find_meta("customHeadersHelper");
    assert_eq!(headers.ty, CatalogType::String);
    assert_eq!(headers.section, "Authentication");
    assert_eq!(headers.placeholder, Some("/path/to/headers-helper.sh"));
    assert!(
        headers
            .desc
            .contains("CLAUDE_CODE_CUSTOM_HEADERS_HELPER_TTL_MS")
    );

    let expiry = find_meta("dialogExpiry");
    assert!(expiry.desc.contains("Most dialogs default to 5m"));

    // 94609fb8: feedbackDrafts marked deprecated in description.
    let drafts = find_meta("feedbackDrafts");
    assert!(drafts.desc.starts_with("Deprecated (SDK 0.3.347):"));

    // 8bbc46c1: crossSessionInbound notes CLAUDE_CONFIG_DIR refusal.
    let inbound = find_meta("crossSessionInbound");
    assert!(inbound.desc.contains("CLAUDE_CONFIG_DIR"));

    // 94ee6dbc: attributionProject notes gateway billing_group_tag.
    let attr_proj = find_meta("attributionProject");
    assert!(attr_proj.desc.contains("admin.billing_group_tag"));

    // Section grouping stays consistent with catalog size.
    let total: usize = catalog_sections().iter().map(|(_, m)| m.len()).sum();
    assert_eq!(total, SDK_SETTINGS_CATALOG.len());
}
