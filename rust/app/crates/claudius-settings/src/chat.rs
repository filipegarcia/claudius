//! SDK 0.3.351 parity (`app/settings/page.tsx` Settings → Chat
//! `promptSuggestionEnabled` row): default-on toggle semantics and the copy
//! explaining the 8-turn idle throttle and the
//! `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true` environment override.

use serde_json::Value;

use crate::catalog::update_key;

/// The `settings.json` key for the Settings → Chat prompt-suggestion toggle.
pub const PROMPT_SUGGESTION_KEY: &str = "promptSuggestionEnabled";

/// The row label shown in Settings → Chat.
pub const PROMPT_SUGGESTION_LABEL: &str = "promptSuggestionEnabled";

/// The environment variable assignment that lifts the 8-turn throttle.
pub const PROMPT_SUGGESTION_ENV_OVERRIDE: &str = "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true";

/// Consecutive turns without user action before the SDK thins out suggestions.
pub const PROMPT_SUGGESTION_THROTTLE_TURNS: usize = 8;

/// Verbatim description of the Settings → Chat `promptSuggestionEnabled` row
/// (`app/settings/page.tsx`).
pub const PROMPT_SUGGESTION_DESCRIPTION: &str = "Show AI-predicted follow-up prompts as clickable chips under the composer after each turn. On by default. After 8 turns in a row with no action by you (such as turns for finished background tasks), suggestions thin out; set CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true to get one after every turn.";

/// Whether prompt suggestions are enabled in `draft` (on by default; only an
/// explicit `false` disables them).
pub fn is_prompt_suggestion_enabled(draft: &Value) -> bool {
    draft.get(PROMPT_SUGGESTION_KEY) != Some(&Value::Bool(false))
}

/// Apply the Settings → Chat `promptSuggestionEnabled` toggle to `draft`:
/// turning it off writes `false`, turning it on removes the key
/// (`update({ promptSuggestionEnabled: b ? undefined : false })`).
pub fn set_prompt_suggestion_enabled(draft: &Value, on: bool) -> Option<Value> {
    update_key(
        draft,
        PROMPT_SUGGESTION_KEY,
        (!on).then_some(Value::Bool(false)),
    )
}
