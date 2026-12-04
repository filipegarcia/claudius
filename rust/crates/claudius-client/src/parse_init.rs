//! `lib/shared/parse-init.ts`: the SDK `system/init` message read into a
//! stable shape (tools, slash commands, subagents, skills, cwd, model,
//! permission mode, the advisor, fast mode, the applied effort and the
//! plugin load errors), tolerant of anything malformed.
//!
//! `plugin_errors` is read here, not through the server's port
//! (`claudius_core::plugins::plugin_error_array`), which doesn't read SDK
//! 0.3.325's `managed_lock` yet (U01q).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::text::{as_str, prop};

/// `PluginLoadError` (SDK 0.3.283): a plugin that hit a load-time error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLoadError {
    pub plugin: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// SDK 0.3.325: a managed-settings `enabledPlugins` entry dropped this
    /// directory copy (parse-init.ts:176).
    #[serde(
        default,
        rename = "managedLock",
        skip_serializing_if = "Option::is_none"
    )]
    pub managed_lock: Option<PluginManagedLock>,
}

/// `PluginManagedLock` (SDK 0.3.325): `name` / `marketplace` are the
/// author's text as sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManagedLock {
    pub plugin_enabled: bool,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marketplace: Option<String>,
}

/// `parseManagedLock(v)`: an object with a boolean `plugin_enabled` and a
/// non-empty string `name` (anything else has neither).
fn parse_managed_lock(l: Option<&Value>) -> Option<PluginManagedLock> {
    let name = optional_string(prop(l, "name"))?;
    let Some(Value::Bool(plugin_enabled)) = prop(l, "plugin_enabled") else {
        return None;
    };
    Some(PluginManagedLock {
        plugin_enabled: *plugin_enabled,
        name,
        marketplace: optional_string(prop(l, "marketplace")),
    })
}

/// `pluginErrorArray(v)`: the rows with non-empty string `plugin`, `type`
/// and `message`; the rest are skipped.
fn plugin_error_array(v: Option<&Value>) -> Vec<PluginLoadError> {
    let Some(Value::Array(rows)) = v else {
        return Vec::new();
    };
    rows.iter()
        .filter(|e| e.is_object())
        .filter_map(|e| {
            let e = Some(e);
            Some(PluginLoadError {
                plugin: optional_string(prop(e, "plugin"))?,
                kind: optional_string(prop(e, "type"))?,
                message: optional_string(prop(e, "message"))?,
                path: optional_string(prop(e, "path")),
                managed_lock: parse_managed_lock(prop(e, "managed_lock")),
            })
        })
        .collect()
}

/// `InitInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitInfo {
    pub tools: Vec<String>,
    pub slash_commands: Vec<String>,
    pub agents: Vec<String>,
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Any non-empty string (the TS casts it to `PermissionMode`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_code_version: Option<String>,
    /// `tools.includes("advisor")`.
    pub advisor_active: bool,
    /// `off`, `cooldown` or `on`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_mode_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_mode_disabled_reason: Option<String>,
    /// `None` when the message has no usable `effort` (`undefined`),
    /// `Some(None)` for an explicit `null` (no effort parameter will be
    /// sent), else the level.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub effort: Option<Option<String>>,
    pub plugin_errors: Vec<PluginLoadError>,
}

/// The applied effort levels `parseInitSystemMessage` accepts.
const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// `stringArray(v)`: the string items of an array, else `[]`.
fn string_array(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// `optionalString(v)`: a non-empty string.
fn optional_string(v: Option<&Value>) -> Option<String> {
    as_str(v).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// `parseInitSystemMessage(msg)`: the init fields of a raw `system/init`
/// message. `msg` may be anything; a field of the wrong type is empty or
/// absent, never an error.
pub fn parse_init_system_message(msg: Option<&Value>) -> InitInfo {
    // `(msg ?? {})`: `null`, like any other non-object, has none of these
    // keys.
    let get = |k: &str| prop(msg, k);
    let tools = string_array(get("tools"));
    let advisor_active = tools.iter().any(|t| t == "advisor");
    let fast_mode_state = as_str(get("fast_mode_state"))
        .filter(|s| matches!(*s, "off" | "cooldown" | "on"))
        .map(str::to_owned);
    let effort = match get("effort") {
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) if EFFORT_LEVELS.contains(&s.as_str()) => Some(Some(s.clone())),
        _ => None,
    };
    let plugin_errors = plugin_error_array(get("plugin_errors"));
    InitInfo {
        tools,
        slash_commands: string_array(get("slash_commands")),
        agents: string_array(get("agents")),
        skills: string_array(get("skills")),
        cwd: optional_string(get("cwd")),
        model: optional_string(get("model")),
        permission_mode: optional_string(get("permissionMode")),
        claude_code_version: optional_string(get("claude_code_version")),
        advisor_active,
        fast_mode_state,
        fast_mode_disabled_reason: optional_string(get("fast_mode_disabled_reason")),
        effort,
        plugin_errors,
    }
}

/// `Option<Option<T>>` in snapshot JSON: absent (`None`, with
/// `skip_serializing_if = "Option::is_none"` and `default`), `null`
/// (`Some(None)`), or the value.
pub(crate) mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize>(
        v: &Option<Option<T>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match v {
            Some(inner) => inner.serialize(s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
        d: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(d).map(Some)
    }
}
