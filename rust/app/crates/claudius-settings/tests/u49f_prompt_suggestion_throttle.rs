//! U49f (`sdk-update-0.3.351-prompt-suggestion-throttle`): exercises the
//! Settings → Chat `promptSuggestionEnabled` row's 8-turn throttle and
//! `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true` environment override copy,
//! search filtering, default-on toggle semantics, and user-scope precedence.

use claudius_settings::Scope;
use claudius_settings::catalog::{KNOWN_KEYS, is_catalog_key, is_other_key, update_key};
use claudius_settings::chat::{
    PROMPT_SUGGESTION_DESCRIPTION, PROMPT_SUGGESTION_ENV_OVERRIDE, PROMPT_SUGGESTION_KEY,
    PROMPT_SUGGESTION_LABEL, PROMPT_SUGGESTION_THROTTLE_TURNS, is_prompt_suggestion_enabled,
};
use claudius_settings::override_note::{
    ScopeSettings, USER_SCOPE_WINS_SETTING_KEYS, setting_overridden_by,
};
use claudius_settings::search::visibility;
use serde_json::json;

#[test]
fn prompt_suggestion_row_explains_eight_turn_throttle_and_env_override() {
    assert_eq!(PROMPT_SUGGESTION_KEY, "promptSuggestionEnabled");
    assert_eq!(PROMPT_SUGGESTION_LABEL, "promptSuggestionEnabled");
    assert_eq!(PROMPT_SUGGESTION_THROTTLE_TURNS, 8);
    assert_eq!(
        PROMPT_SUGGESTION_ENV_OVERRIDE,
        "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true"
    );

    // Exact assertions from tests/e2e/sdk-update-0.3.351-prompt-suggestion-throttle.spec.ts.
    assert!(
        PROMPT_SUGGESTION_DESCRIPTION.contains("After 8 turns in a row with no action by you"),
        "description must explain the 8-turn throttle"
    );
    assert!(
        PROMPT_SUGGESTION_DESCRIPTION.contains(PROMPT_SUGGESTION_ENV_OVERRIDE),
        "description must mention the env override"
    );
    assert_eq!(
        PROMPT_SUGGESTION_DESCRIPTION,
        "Show AI-predicted follow-up prompts as clickable chips under the composer after each turn. On by default. After 8 turns in a row with no action by you (such as turns for finished background tasks), suggestions thin out; set CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true to get one after every turn."
    );
}

#[test]
fn searching_prompt_suggestion_enabled_reveals_chat_section_only() {
    let vis = visibility("promptSuggestionEnabled", false, true);
    assert!(
        vis.chat,
        "Chat section should match promptSuggestionEnabled"
    );
    assert!(vis.filtered());
    assert!(!vis.no_matches());
    assert!(vis.catalog.is_empty());
    assert!(!vis.other);

    // Case-insensitive & phrase queries also reveal the Chat section.
    assert!(visibility("PROMPTSUGGESTIONENABLED", false, true).chat);
    assert!(visibility("prompt suggestion", false, true).chat);

    // Raw JSON mode ignores the query and keeps all sections unfiltered.
    let raw = visibility("promptSuggestionEnabled", true, true);
    assert!(raw.chat);
    assert!(!raw.filtered());
}

#[test]
fn prompt_suggestion_is_known_key_and_not_in_other_or_catalog() {
    assert!(KNOWN_KEYS.contains(&PROMPT_SUGGESTION_KEY));
    assert!(!is_catalog_key(PROMPT_SUGGESTION_KEY));
    assert!(!is_other_key(PROMPT_SUGGESTION_KEY, &json!(false)));
    assert!(!is_other_key(PROMPT_SUGGESTION_KEY, &json!(true)));
}

#[test]
fn prompt_suggestion_toggle_is_default_on_and_omits_redundant_true() {
    let empty = json!({});
    assert!(is_prompt_suggestion_enabled(&empty));

    let disabled =
        update_key(&empty, PROMPT_SUGGESTION_KEY, Some(json!(false))).expect("object draft");
    assert_eq!(disabled, json!({ "promptSuggestionEnabled": false }));
    assert!(!is_prompt_suggestion_enabled(&disabled));

    // Re-enabling removes the key instead of writing redundant `true`.
    let reenabled = update_key(&disabled, PROMPT_SUGGESTION_KEY, None).expect("object draft");
    assert_eq!(reenabled, json!({}));
    assert!(is_prompt_suggestion_enabled(&reenabled));

    // Explicit `true` in a hand-edited file is also treated as on.
    assert!(is_prompt_suggestion_enabled(
        &json!({ "promptSuggestionEnabled": true })
    ));
}

#[test]
fn prompt_suggestion_user_scope_wins_no_override_note() {
    assert!(USER_SCOPE_WINS_SETTING_KEYS.contains(&PROMPT_SUGGESTION_KEY));

    let user = json!({});
    let project = json!({ "promptSuggestionEnabled": false });
    let local = json!({ "promptSuggestionEnabled": false });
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

    assert_eq!(
        setting_overridden_by(PROMPT_SUGGESTION_KEY, Scope::User, &scopes),
        None
    );
}
