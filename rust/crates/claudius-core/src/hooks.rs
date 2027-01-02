//! Hooks in Claude Code settings files: `lib/server/hooks.ts`. The `hooks`
//! key of each settings scope ([`settings`]: user, project, local) maps an
//! event name to a list of matcher groups; `disableAllHooks` turns them all
//! off for that scope.
//!
//! A handler's own shape is never read here: the engine runs the hooks, so
//! the server only edits them. The two shape readers the editor needs live
//! here anyway ([`is_legacy_agent_hook`], [`legacy_agent_hook_name`]) with
//! the event rules, from `lib/shared/hook-events.ts`.
//!
//! Values are read the way the TS reads them off whatever `JSON.parse`
//! gave: a settings file holding `null` throws on the property read, any
//! other non-object has no `hooks`, and a `hooks` value that isn't an object
//! (or array) is `{}`. An event's entry is copied with `.slice()`, so a
//! string entry copies and then throws on `push` / `splice`, and any other
//! non-array entry throws on the `slice`, with V8's messages. Writes are
//! `writeSettings` of the spread settings, keys in place.

use claudius_agent::js;
use serde_json::{Map, Value};

use crate::js_string::stringify;
use crate::settings::{self, Scope};
use crate::skills::Thrown;

/// `HOOK_EVENT_NAMES` (`lib/shared/hook-events.ts`).
pub const HOOK_EVENT_NAMES: [&str; 35] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "SessionStart",
    "SessionEnd",
    "Stop",
    "StopFailure",
    "Interrupt",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
    "PostCompact",
    "PreModelSwitch",
    "PostModelSwitch",
    "PermissionRequest",
    "PermissionDenied",
    "Setup",
    "TeammateIdle",
    "TaskCreated",
    "TaskCompleted",
    "Elicitation",
    "ElicitationResult",
    "ConfigChange",
    "WorktreeCreate",
    "WorktreeRemove",
    "InstructionsLoaded",
    "CwdChanged",
    "FileChanged",
    "DirectoryAdded",
    "MessageDisplay",
    "PreSkillShellCommand",
];

/// `AGENT_HANDLER_DISALLOWED_EVENTS`: an `agent` handler the engine won't
/// run on these events (CC 2.1.280, SDK 0.3.332).
pub const AGENT_HANDLER_DISALLOWED_EVENTS: [&str; 2] =
    ["PermissionRequest", "PreSkillShellCommand"];

/// `PROMPT_HANDLER_DISALLOWED_EVENTS`: a `prompt` handler the engine won't
/// run on these events (SDK 0.3.332).
pub const PROMPT_HANDLER_DISALLOWED_EVENTS: [&str; 1] = ["PreSkillShellCommand"];

/// `agentHandlerAllowed(event)`.
pub fn agent_handler_allowed(event: &str) -> bool {
    !AGENT_HANDLER_DISALLOWED_EVENTS.contains(&event)
}

/// `promptHandlerAllowed(event)` (SDK 0.3.332).
pub fn prompt_handler_allowed(event: &str) -> bool {
    !PROMPT_HANDLER_DISALLOWED_EVENTS.contains(&event)
}

/// `handlerTypeAllowed(type, event)` (SDK 0.3.332): whether the engine runs a
/// handler of `handler_type` on `event`.
pub fn handler_type_allowed(handler_type: &str, event: &str) -> bool {
    match handler_type {
        "agent" => agent_handler_allowed(event),
        "prompt" => prompt_handler_allowed(event),
        _ => true,
    }
}

/// The events a handler's `if` is evaluated on; on another, Claude Code
/// doesn't run a handler that has one (docs: hooks, "Common fields").
pub const IF_EVENTS: [&str; 6] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "PermissionDenied",
    "PreSkillShellCommand",
];

/// The events without matcher support: a group's hooks always run (docs:
/// hooks, "Matcher patterns").
pub const NO_MATCHER_EVENTS: [&str; 10] = [
    "UserPromptSubmit",
    "PostToolBatch",
    "Stop",
    "TeammateIdle",
    "TaskCreated",
    "TaskCompleted",
    "WorktreeCreate",
    "WorktreeRemove",
    "MessageDisplay",
    "CwdChanged",
];

/// Whether a handler with an `if` runs on `event`.
pub fn if_allowed(event: &str) -> bool {
    IF_EVENTS.contains(&event)
}

/// Whether `event` reads its groups' `matcher`.
pub fn matcher_allowed(event: &str) -> bool {
    !NO_MATCHER_EVENTS.contains(&event)
}

/// A part of a tool event's `matcher` that names an MCP server and no tool,
/// such as `mcp__memory`: letters, digits, `_`, `-`, spaces, `,` and `|`
/// alone are compared as whole names, so it matches nothing.
pub fn server_only_matcher<'a>(event: &str, matcher: &'a str) -> Option<&'a str> {
    let exact = |c: char| c.is_ascii_alphanumeric() || "_- ,|".contains(c);
    if !if_allowed(event) || !matcher.chars().all(exact) {
        return None;
    }
    matcher.split(['|', ',']).map(str::trim).find(|name| {
        name.strip_prefix("mcp__")
            .is_some_and(|rest| !rest.trim_end_matches('_').contains("__"))
    })
}

/// `isLegacyAgentHook(h)` (CC 2.1.300): an agent hook saved in the old
/// `{type:"agent", agent:"<name>"}` shape, which the engine's schema skips
/// at load because it has no `prompt`. Only a missing or non-string
/// `prompt` is the skipped shape — an empty string still loads — and only
/// such a hook is flagged (the 2.1.300 review).
pub fn is_legacy_agent_hook(handler: &Value) -> bool {
    // `!h || typeof h !== "object"`: an array is an object, whose `type` is
    // `undefined`.
    match handler {
        Value::Object(_) | Value::Array(_) => {
            handler.get("type").and_then(Value::as_str) == Some("agent")
                && !matches!(handler.get("prompt"), Some(Value::String(_)))
        }
        _ => false,
    }
}

/// `legacyAgentHookName(h)`: the legacy hook's subagent name, for display;
/// `None` unless it is a non-blank string (JS `trim`).
pub fn legacy_agent_hook_name(handler: &Value) -> Option<&str> {
    if !is_legacy_agent_hook(handler) {
        return None;
    }
    match handler.get("agent") {
        Some(Value::String(name)) if !js::trim(name).is_empty() => Some(name),
        _ => None,
    }
}

/// The three settings scopes, in `listAll`'s order.
pub const SCOPES: [(Scope, &str); 3] = [
    (Scope::User, "user"),
    (Scope::Project, "project"),
    (Scope::Local, "local"),
];

fn scope_name(scope: Scope) -> &'static str {
    SCOPES
        .iter()
        .find(|(s, _)| *s == scope)
        .map_or("user", |(_, n)| n)
}

/// `readSettings(scope, cwd)` for a property read: `null` throws.
fn read_object(scope: Scope, cwd: &str, key: &str) -> Result<Map<String, Value>, Thrown> {
    settings::read_for_save_js(scope, cwd)?
        .ok_or_else(|| Thrown::type_error(settings::null_property_error(key)))
}

/// `readHooks(settings)`: `settings.hooks` when it's an object or array.
fn read_hooks(settings: &Map<String, Value>) -> Value {
    match settings.get("hooks") {
        Some(v @ (Value::Object(_) | Value::Array(_))) => v.clone(),
        _ => Value::Object(Map::new()),
    }
}

/// `{ ...hooks }`.
fn spread(hooks: &Value) -> Map<String, Value> {
    settings::spread(hooks)
}

/// The event's groups: `(hooks[event] ?? []).slice()`. `Ok(Err(text))` is
/// a string entry, which copies but has no `push` / `splice`.
fn groups(hooks: &Value, event: &str) -> Result<Result<Vec<Value>, Vec<u16>>, Thrown> {
    let entry = match hooks {
        Value::Object(m) => m.get(event),
        _ => None,
    };
    match entry {
        None | Some(Value::Null) => Ok(Ok(Vec::new())),
        Some(Value::Array(items)) => Ok(Ok(items.clone())),
        Some(Value::String(s)) => Ok(Err(s.encode_utf16().collect())),
        Some(_) => Err(Thrown::type_error(
            "(hooks[event] ?? []).slice is not a function",
        )),
    }
}

/// `hooks`, or a part of it, to show: an object's `headers` keeps its names,
/// with `"[REDACTED]"` as each value.
fn without_header_values(v: &Value) -> Value {
    match v {
        Value::Array(items) => items.iter().map(without_header_values).collect(),
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| match v {
                Value::Object(headers) if k == "headers" => {
                    let names = headers.keys();
                    let hidden = names.map(|n| (n.clone(), crate::mcp_config::MCP_REDACTED.into()));
                    (k.clone(), Value::Object(hidden.collect()))
                }
                v => (k.clone(), without_header_values(v)),
            })
            .collect(),
        v => v.clone(),
    }
}

/// A `ScopedHooks`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopedHooks {
    pub scope: Scope,
    pub path: String,
    pub disable_all_hooks: bool,
    /// The scope's `hooks` (an object, or an array kept as is).
    pub hooks: Value,
}

impl ScopedHooks {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("scope".into(), Value::from(scope_name(self.scope)));
        m.insert("path".into(), Value::from(self.path.clone()));
        m.insert(
            "disableAllHooks".into(),
            Value::Bool(self.disable_all_hooks),
        );
        m.insert("hooks".into(), without_header_values(&self.hooks));
        Value::Object(m)
    }
}

/// `listAll(cwd)`: user, project, local, each read in turn (the first that
/// throws is the error).
pub fn list_all(cwd: &str) -> Result<Vec<ScopedHooks>, Thrown> {
    let mut out = Vec::new();
    for (scope, _) in SCOPES {
        let settings = read_object(scope, cwd, "disableAllHooks")?;
        out.push(ScopedHooks {
            scope,
            path: settings::path_for(scope, cwd)
                .to_string_lossy()
                .into_owned(),
            disable_all_hooks: settings.get("disableAllHooks").is_some_and(js::truthy),
            hooks: read_hooks(&settings),
        });
    }
    Ok(out)
}

/// `addGroup(scope, cwd, event, group)`: `group` appended to the event's
/// list.
pub fn add_group(scope: Scope, cwd: &str, event: &str, group: &Value) -> Result<(), Thrown> {
    settings::with_settings_lock(scope, cwd, || {
        let mut settings = read_object(scope, cwd, "hooks")?;
        let hooks = read_hooks(&settings);
        let Ok(mut arr) = groups(&hooks, event)? else {
            return Err(Thrown::type_error("arr.push is not a function"));
        };
        arr.push(group.clone());
        let mut next_hooks = spread(&hooks);
        next_hooks.insert(event.to_owned(), Value::Array(arr));
        settings.insert("hooks".into(), Value::Object(next_hooks));
        settings::write_settings(scope, cwd, &settings)?;
        Ok(())
    })
}

/// What [`remove_group_if`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    Removed,
    /// No group at that index.
    Missing,
    /// Another group than the expected one is there, and stays.
    Changed,
}

/// `removeGroup(scope, cwd, event, index)`: whether there was a group at
/// `index` (`splice` truncates a fractional one); an emptied event goes.
pub fn remove_group(scope: Scope, cwd: &str, event: &str, index: f64) -> Result<bool, Thrown> {
    Ok(remove_group_if(scope, cwd, event, index, None)? == Removal::Removed)
}

/// [`remove_group`] of the group `expected`, when that is given. An index
/// alone can name another group by now than the one that was shown.
pub fn remove_group_if(
    scope: Scope,
    cwd: &str,
    event: &str,
    index: f64,
    expected: Option<&Value>,
) -> Result<Removal, Thrown> {
    settings::with_settings_lock(scope, cwd, || {
        let mut settings = read_object(scope, cwd, "hooks")?;
        let hooks = read_hooks(&settings);
        let arr = groups(&hooks, event)?;
        let len = match &arr {
            Ok(items) => items.len(),
            Err(units) => units.len(),
        };
        // NaN passes both, and `splice` reads it as 0, as `as usize` does.
        if index < 0.0 || index >= len as f64 {
            return Ok(Removal::Missing);
        }
        let Ok(mut arr) = arr else {
            return Err(Thrown::type_error("arr.splice is not a function"));
        };
        let at = index.trunc() as usize;
        // The client was given no header values, so neither side has any here.
        let shown = |g: &Value| stringify(&without_header_values(g));
        if expected.is_some_and(|e| shown(e) != shown(&arr[at])) {
            return Ok(Removal::Changed);
        }
        arr.remove(at);
        let mut next_hooks = spread(&hooks);
        if arr.is_empty() {
            next_hooks.shift_remove(event);
        } else {
            next_hooks.insert(event.to_owned(), Value::Array(arr));
        }
        settings.insert("hooks".into(), Value::Object(next_hooks));
        settings::write_settings(scope, cwd, &settings)?;
        Ok(Removal::Removed)
    })
}

/// `setDisableAllHooks(scope, cwd, disabled)`: `true` sets the key, `false`
/// removes it.
pub fn set_disable_all_hooks(scope: Scope, cwd: &str, disabled: bool) -> Result<(), Thrown> {
    settings::with_settings_lock(scope, cwd, || {
        let mut next = settings::read_for_save_map(scope, cwd)?;
        if disabled {
            next.insert("disableAllHooks".into(), Value::Bool(true));
        } else {
            next.shift_remove("disableAllHooks");
        }
        settings::write_settings(scope, cwd, &next)?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_hook_is_shown_without_its_header_values() {
        let hook = |v: &str| {
            json!({"Stop": [{"hooks": [
                {"type": "http", "url": "https://h/x", "headers": {"Authorization": v}},
            ]}]})
        };
        let scoped = ScopedHooks {
            scope: Scope::User,
            path: String::new(),
            disable_all_hooks: false,
            hooks: hook("marker"),
        };
        assert_eq!(scoped.to_json()["hooks"], hook("[REDACTED]"));
    }

    #[test]
    fn pre_skill_shell_command_and_handler_type_allowed() {
        assert_eq!(HOOK_EVENT_NAMES.len(), 35);
        assert!(HOOK_EVENT_NAMES.contains(&"PreSkillShellCommand"));
        assert!(HOOK_EVENT_NAMES.contains(&"Interrupt"));

        assert!(!agent_handler_allowed("PreSkillShellCommand"));
        assert!(!prompt_handler_allowed("PreSkillShellCommand"));
        assert!(!handler_type_allowed("agent", "PreSkillShellCommand"));
        assert!(!handler_type_allowed("prompt", "PreSkillShellCommand"));
        for ty in ["command", "http", "mcp_tool"] {
            assert!(handler_type_allowed(ty, "PreSkillShellCommand"), "{ty}");
        }

        assert!(!agent_handler_allowed("PermissionRequest"));
        assert!(prompt_handler_allowed("PermissionRequest"));
        assert!(!handler_type_allowed("agent", "PermissionRequest"));
        assert!(handler_type_allowed("prompt", "PermissionRequest"));

        assert!(handler_type_allowed("agent", "PreToolUse"));
        assert!(handler_type_allowed("prompt", "PreToolUse"));
    }
}
