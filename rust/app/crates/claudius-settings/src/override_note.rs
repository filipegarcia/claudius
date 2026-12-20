//! CC 2.1.327 parity (`lib/shared/setting-override.ts`): notes when a
//! higher-precedence settings file (`user < project < local`) also sets a
//! single-value key, so the value on a lower tab doesn't take effect.

use serde_json::Value;

use crate::data::Scope;

/// Lowest to highest precedence.
const PRECEDENCE: [Scope; 3] = [Scope::User, Scope::Project, Scope::Local];

fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "User",
        Scope::Project => "Project",
        Scope::Local => "Local",
    }
}

/// Merged across scopes (object / list values) — never "overridden".
pub const MERGED_SETTING_KEYS: [&str; 4] = ["permissions", "env", "hooks", "enabledPlugins"];

/// Keys where the user-scope value wins in Claudius, so a project or local
/// value doesn't override it (`USER_SCOPE_WINS_SETTING_KEYS`).
pub const USER_SCOPE_WINS_SETTING_KEYS: [&str; 19] = [
    // session.ts flag layer
    "includeCoAuthoredBy",
    "advisorModel",
    "workflowSizeGuideline",
    "crossSessionInbound",
    // read from the user file only
    "promptSuggestionEnabled",
    "queueDispatchMode",
    "spinnerTipsEnabled",
    "spellcheckEnabled",
    "emojiCompletionEnabled",
    "showMessageTimestamps",
    "timeFormat",
    "timeZone",
    "maxProseWidth",
    "prefersReducedMotion",
    "autoContinueAtUsageLimit",
    "disableAutoMode",
    "maxEffortLevel",
    "sessionRecapEnabled",
    "feedbackSurveyRate",
];

/// Keys the engine honors only from managed (policy) settings, so no
/// user/project/local file "takes precedence" — none of them applies.
pub const MANAGED_ONLY_SETTING_KEYS: [&str; 2] = [
    "forceLoginGatewayUrl",
    // CC 2.1.335 — sdk.d.ts: "Only honored from managed settings; ignored in
    // user, project, local and --settings sources."
    "disableWindowsBashCommandSplit",
];

/// The higher-precedence scope and file path that overrides a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingOverride {
    pub scope: Scope,
    pub path: String,
}

/// One loaded scope's settings and file path.
#[derive(Clone, Copy, Debug)]
pub struct ScopeSettings<'a> {
    pub scope: Scope,
    pub path: &'a str,
    pub settings: &'a Value,
}

fn is_scalar(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_))
}

/// Default file path for `scope` at workspace `cwd`, matching `pathFor` in
/// `lib/server/settings.ts` for note formatting when the API response omits
/// `path`.
pub fn default_scope_path(scope: Scope, cwd: &str) -> String {
    match scope {
        Scope::User => "~/.claude/settings.json".to_owned(),
        Scope::Project => format!("{cwd}/.claude/settings.json"),
        Scope::Local => format!("{cwd}/.claude/settings.local.json"),
    }
}

/// The highest-precedence scope above `scope` that sets `key` to a scalar, or
/// `None` when nothing overrides it. An empty string counts: some keys give it
/// meaning (e.g. `attributionProject: ""` names no Project).
pub fn setting_overridden_by(
    key: &str,
    scope: Scope,
    scopes: &[ScopeSettings<'_>],
) -> Option<SettingOverride> {
    if MERGED_SETTING_KEYS.contains(&key)
        || USER_SCOPE_WINS_SETTING_KEYS.contains(&key)
        || MANAGED_ONLY_SETTING_KEYS.contains(&key)
    {
        return None;
    }
    let from = PRECEDENCE.iter().position(|&s| s == scope)?;
    for &higher_scope in PRECEDENCE[from + 1..].iter().rev() {
        if let Some(higher) = scopes.iter().find(|s| s.scope == higher_scope)
            && higher.settings.get(key).is_some_and(is_scalar)
        {
            return Some(SettingOverride {
                scope: higher.scope,
                path: higher.path.to_owned(),
            });
        }
    }
    None
}

/// The row's note, e.g. `"Project (.claude/settings.json) takes precedence"`.
/// Avoids the word "overridden": the row badge already uses it to mean "set
/// in this file". Project and local paths are shown from `.claude/` on.
pub fn setting_override_note(o: &SettingOverride) -> String {
    let unix = o.path.rfind("/.claude/");
    let win = o.path.rfind("\\.claude\\");
    let at = match (unix, win) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let file = match at {
        Some(idx) => &o.path[idx + 1..],
        None => o.path.as_str(),
    };
    format!("{} ({file}) takes precedence", scope_label(o.scope))
}
