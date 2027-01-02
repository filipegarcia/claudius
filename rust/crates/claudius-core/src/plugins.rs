//! Plugins: port of `lib/server/plugins.ts` and the `lib/shared` helpers it
//! runs on: `marketplace-settings.ts` (the redacted marketplace views and
//! the structural edits), `plugin-ref-lint.ts`'s `lintMarketplaceName`,
//! `plugin-metadata.ts`, `plugin-config.ts`, `parse-init.ts`'s
//! `plugin_errors` reader, `reload-plugins.ts`'s `isForceReload` and
//! `settings-load-error.ts`'s `pluginSettingsWriteBlockedMessage`. The
//! routes are `claudius-server`'s `plugins.rs`.
//!
//! What lives where:
//! * a scope's plugin state is in its settings file ([`settings::path_for`]):
//!   `enabledPlugins` (a plugin is enabled by `"<id>": true`; disabling
//!   deletes the key, and the last one drops `enabledPlugins`),
//!   `extraKnownMarketplaces` (alias `additionalMarketplaces`),
//!   `strictKnownMarketplaces` (alias `allowedMarketplaces`),
//!   `blockedMarketplaces` and `pluginConfigs`;
//! * the marketplaces Claude Code has cloned are under
//!   `homedir()/.claude/plugins/marketplaces/<name>/.claude-plugin/
//!   marketplace.json`, with the public install counts in
//!   `homedir()/.claude/plugins/install-counts-cache.json`;
//! * an installed plugin's own `plugin.json` is at the path its live
//!   session's CLI reports (`reload_plugins`).
//!
//! Values follow the JS the TS runs on them. Settings files are read the
//! way [`settings`] reads them (a literal `null` file makes property reads
//! throw, a primitive one makes `in` throw) and written as
//! `JSON.stringify(next, null, 2)`, so untouched keys, key order and number
//! text come out as the TS writes them. `obj[key] = v` with key `__proto__`
//! only lands when the object has that own key (otherwise JS runs the
//! prototype setter, which adds nothing), and `String(key)` throws for an
//! object with its own `toString`. The other files are parsed like
//! `JSON.parse` (lossy UTF-8, a BOM is a syntax error); a number past f64 is
//! JS `Infinity`, kept apart from `null` where the TS can tell them apart
//! (an install count, a `userConfig` default).

use std::cmp::Ordering;
use std::collections::HashSet;

use claudius_agent::js;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::db_agents;
use crate::fs_list::{self, DirentKind};
use crate::mcp_config::OBJECT_PROTOTYPE_KEYS;
use crate::node_fs::{self, NodeError};
use crate::node_path;
use crate::paths;
use crate::settings::{self, Scope, SettingsError};

/// Why a plugins call failed: the TS function threw.
#[derive(Debug, thiserror::Error)]
pub enum PluginsError {
    /// `readSettings` / `writeSettings` threw. `SettingsError::Parse` is the
    /// `SettingsParseError` the routes tell apart.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// A `TypeError` (V8's message).
    #[error("TypeError: {0}")]
    Type(String),
    /// `listAvailable`'s `readdir` (Node's message).
    #[error(transparent)]
    Io(#[from] NodeError),
}

type Result<T> = std::result::Result<T, PluginsError>;

const SCOPES: [(Scope, &str); 3] = [
    (Scope::User, "user"),
    (Scope::Project, "project"),
    (Scope::Local, "local"),
];

// ─── JS object semantics ─────────────────────────────────────────────────

/// `obj[key] = v` on a plain object built from JSON: an existing key keeps
/// its place. `__proto__` that isn't an own key runs the prototype setter
/// (an object or `null` becomes the prototype, anything else is ignored),
/// which adds no own key.
fn js_set(obj: &mut Map<String, Value>, key: &str, v: Value) {
    if key == "__proto__" && !obj.contains_key(key) {
        return;
    }
    obj.insert(key.to_owned(), v);
}

/// `delete obj[key]`: own keys only, the others keep their order.
fn js_delete(obj: &mut Map<String, Value>, key: &str) {
    obj.shift_remove(key);
}

/// `String(v)` (`ToPropertyKey`) for a request-body value parsed with
/// [`db_agents::json_parse`] (its infinities print as JS prints them). An
/// object with its own `toString` throws, and so does an array holding one.
pub fn property_key(v: &Value) -> Result<String> {
    if let Some(f) = db_agents::infinity(v) {
        return Ok(if f > 0.0 { "Infinity" } else { "-Infinity" }.into());
    }
    match v {
        Value::Object(m) if m.contains_key("toString") => Err(PluginsError::Type(
            "Cannot convert object to primitive value".into(),
        )),
        Value::Array(items) => Ok(items
            .iter()
            .map(|item| match item {
                Value::Null => Ok(String::new()),
                item => property_key(item),
            })
            .collect::<Result<Vec<_>>>()?
            .join(",")),
        v => Ok(js::to_string(Some(v))),
    }
}

/// `String(v)` of a settings value as V8 prints it in a `TypeError` (a
/// `Value::Null` that isn't a literal `null` is a number past f64).
fn settings_text(v: &Value, literal_null: bool) -> String {
    match v {
        Value::Null if !literal_null => "Infinity".into(),
        v => js::to_string(Some(v)),
    }
}

/// A settings file's value as `readSettings` returns it.
struct Settings {
    value: Value,
    /// The file is a literal `null` (property reads throw).
    null: bool,
}

impl Settings {
    fn read(scope: Scope, cwd: &str) -> Result<Settings> {
        let (value, null) = settings::read_for_save(scope, cwd)?;
        Ok(Settings { value, null })
    }

    /// `settings.key`: `undefined` for a non-object; a `null` file throws.
    fn get(&self, key: &str) -> Result<Option<&Value>> {
        if self.null {
            return Err(PluginsError::Type(settings::null_property_error(key)));
        }
        Ok(self.value.as_object().and_then(|m| m.get(key)))
    }

    /// `aliased(settings, canonical, alias)`: `canonical in s ? s[canonical]
    /// : s[alias]`. `in` throws on a primitive (or `null`) file.
    fn aliased(&self, canonical: &str, alias: &str) -> Result<Option<&Value>> {
        match &self.value {
            Value::Object(m) => Ok(m.get(canonical).or_else(|| m.get(alias))),
            Value::Array(_) => Ok(None),
            v => Err(PluginsError::Type(format!(
                "Cannot use 'in' operator to search for '{canonical}' in {}",
                settings_text(v, self.null)
            ))),
        }
    }

    /// `{ ...settings }`.
    fn spread(&self) -> Map<String, Value> {
        settings::spread(&self.value)
    }
}

// ─── parse-init.ts ───────────────────────────────────────────────────────

/// `PluginLoadError` (SDK 0.3.283, parse-init.ts): a plugin that hit a
/// load-time error. Serializes as the TS row, keys in its order:
/// `{plugin, type, message, path?, managedLock?}`.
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
/// author's text as sent. `{pluginEnabled, name, marketplace?}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManagedLock {
    pub plugin_enabled: bool,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marketplace: Option<String>,
}

/// `optionalString(e[key])` (parse-init.ts:142): a non-empty string.
fn optional_string(e: &Map<String, Value>, key: &str) -> Option<String> {
    e.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// `parseManagedLock(v)` (parse-init.ts:152): an object with a boolean
/// `plugin_enabled` and a non-empty string `name`; `marketplace` only when
/// a non-empty string. Anything else has none.
fn parse_managed_lock(v: Option<&Value>) -> Option<PluginManagedLock> {
    let l = v?.as_object()?;
    let Some(&Value::Bool(plugin_enabled)) = l.get("plugin_enabled") else {
        return None;
    };
    Some(PluginManagedLock {
        plugin_enabled,
        name: optional_string(l, "name")?,
        marketplace: optional_string(l, "marketplace"),
    })
}

/// `pluginErrorArray(v)` (parse-init.ts:165), the one reader of a
/// `system/init`'s `plugin_errors` (the client's `parseInitSystemMessage`
/// uses it too): the rows that have non-empty `plugin`, `type` and
/// `message` strings, with `path` when a non-empty string and `managedLock`
/// when [`parse_managed_lock`] reads one. Anything else is `[]`.
pub fn plugin_load_errors(v: Option<&Value>) -> Vec<PluginLoadError> {
    let Some(rows) = v.and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(Value::as_object)
        .filter_map(|e| {
            Some(PluginLoadError {
                plugin: optional_string(e, "plugin")?,
                kind: optional_string(e, "type")?,
                message: optional_string(e, "message")?,
                path: optional_string(e, "path"),
                managed_lock: parse_managed_lock(e.get("managed_lock")),
            })
        })
        .collect()
}

/// [`plugin_load_errors`] as the JSON rows `getPluginLoadErrors()` hands
/// `GET /api/plugins` (`pluginErrors`).
pub fn plugin_error_array(v: Option<&Value>) -> Vec<Value> {
    plugin_load_errors(v)
        .iter()
        .map(|e| serde_json::to_value(e).expect("strings and a bool"))
        .collect()
}

// ─── reload-plugins.ts, settings-load-error.ts ───────────────────────────

/// `isForceReload(value)`: the `?force=` of the reload route.
pub fn is_force_reload(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true"))
}

/// `pluginSettingsWriteBlockedMessage(path, reason)`: the 422 a plugin
/// write gets when its scope's settings file doesn't load.
pub fn plugin_settings_write_blocked_message(path: &str, reason: &str) -> String {
    format!(
        "{path} doesn't load ({reason}) — fix it before Claudius can change plugins there. The file was not changed."
    )
}

// ─── plugin-metadata.ts ──────────────────────────────────────────────────

/// `pluginSubdirFromSource(source)`: a marketplace entry's plugin dir,
/// relative to the marketplace: a string `source`, or an object's string
/// `path`; one leading `./` dropped, then JS-trimmed; `None` when empty.
pub fn plugin_subdir_from_source(source: Option<&Value>) -> Option<String> {
    let raw = match source? {
        Value::String(s) => s.as_str(),
        Value::Object(m) => m.get("path")?.as_str()?,
        _ => return None,
    };
    let trimmed = js::trim(raw.strip_prefix("./").unwrap_or(raw));
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// `typeof v === "string" && v.trim().length > 0 ? v : undefined`.
fn non_empty(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !js::trim(s).is_empty())
        .map(str::to_owned)
}

/// `mergePluginMeta(entry, manifest)`: the entry's `description` /
/// `displayName`, else the manifest's (each a string with non-blank text).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginMeta {
    pub description: Option<String>,
    pub display_name: Option<String>,
}

pub fn merge_plugin_meta(entry: Option<&Value>, manifest: Option<&Value>) -> PluginMeta {
    let field =
        |k: &str| non_empty(js::prop(entry, k)).or_else(|| non_empty(js::prop(manifest, k)));
    PluginMeta {
        description: field("description"),
        display_name: field("displayName"),
    }
}

// ─── plugin-config.ts ────────────────────────────────────────────────────

/// `parseUserConfig(manifest)`: the `userConfig` option schema, entries in
/// JS key order, non-object entries skipped. `twin` is the same manifest as
/// [`db_agents::json_parse`] reads it, so a `default` past f64 (JS
/// `Infinity`, a number) is told apart from `null`.
pub fn parse_user_config(manifest: &Value, twin: &Value) -> Vec<Value> {
    let Some(uc) = manifest.get("userConfig").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, raw) in js::own_keys_order(uc) {
        let Some(raw) = raw.as_object() else { continue };
        let enum_options = raw
            .get("options")
            .and_then(Value::as_array)
            .filter(|a| a.iter().all(Value::is_string));
        let kind = if enum_options.is_some() {
            "enum"
        } else {
            match raw.get("type").and_then(Value::as_str) {
                Some("boolean") => "boolean",
                Some("number" | "integer") => "number",
                Some("array") => "array",
                _ => "string",
            }
        };
        let default = match raw.get("default") {
            Some(v @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => Some(v.clone()),
            Some(v @ Value::Array(a)) if a.iter().all(Value::is_string) => Some(v.clone()),
            // `Infinity`: a number, which JSON.stringify writes as `null`.
            Some(Value::Null)
                if db_agents::infinity(&twin["userConfig"][name.as_str()]["default"]).is_some() =>
            {
                Some(Value::Null)
            }
            _ => None,
        };
        let mut o = Map::new();
        o.insert("name".into(), json!(name));
        o.insert("type".into(), json!(kind));
        if let Some(t) = raw.get("title").and_then(Value::as_str) {
            o.insert("title".into(), json!(t));
        }
        if let Some(d) = raw.get("description").and_then(Value::as_str) {
            o.insert("description".into(), json!(d));
        }
        if let Some(d) = default {
            o.insert("default".into(), d);
        }
        if let Some(opts) = enum_options {
            o.insert("options".into(), Value::Array(opts.clone()));
        }
        o.insert(
            "sensitive".into(),
            json!(raw.get("sensitive") == Some(&Value::Bool(true))),
        );
        out.push(Value::Object(o));
    }
    out
}

/// `setPluginOption(pluginConfigs, pluginId, name, value)`: set (or, with
/// `None`, clear) `pluginConfigs[pluginId].options[name]`, keeping every
/// other plugin and key, pruning emptied containers. `None` when the map
/// ends up empty (the caller drops `pluginConfigs`).
pub fn set_plugin_option(
    plugin_configs: Option<&Value>,
    plugin_id: &str,
    name: &str,
    value: Option<&Value>,
) -> Option<Map<String, Value>> {
    let spread_obj = |v: Option<&Value>| v.and_then(Value::as_object).cloned().unwrap_or_default();
    // An inherited `base[pluginId]` (a function, or `Object.prototype` for
    // `__proto__`) spreads to `{}` too.
    let mut base = spread_obj(plugin_configs);
    let mut entry = spread_obj(base.get(plugin_id));
    let mut options = spread_obj(entry.get("options"));
    match value {
        None => js_delete(&mut options, name),
        Some(v) => js_set(&mut options, name, v.clone()),
    }
    if options.is_empty() {
        js_delete(&mut entry, "options");
    } else {
        js_set(&mut entry, "options", Value::Object(options));
    }
    if entry.is_empty() {
        js_delete(&mut base, plugin_id);
    } else {
        js_set(&mut base, plugin_id, Value::Object(entry));
    }
    (!base.is_empty()).then_some(base)
}

const HOOK_WALK_MAX_DEPTH: usize = 6;

/// `hooksHaveCommand(config)` (`lib/shared/plugin-config.ts`, CC 2.1.336):
/// whether a hooks config holds at least one `{type: "command", command: <string>}`
/// entry. Accepts both the `hooks.json` file shape and an inline manifest
/// `hooks` object/array. Depth-capped at 6.
pub fn hooks_have_command(config: &Value) -> bool {
    hooks_have_command_depth(config, 0)
}

fn hooks_have_command_depth(config: &Value, depth: usize) -> bool {
    if depth > HOOK_WALK_MAX_DEPTH {
        return false;
    }
    match config {
        Value::Array(items) => items.iter().any(|c| hooks_have_command_depth(c, depth + 1)),
        Value::Object(o) => {
            if o.get("type").and_then(Value::as_str) == Some("command")
                && o.get("command").is_some_and(Value::is_string)
            {
                return true;
            }
            o.values().any(|v| hooks_have_command_depth(v, depth + 1))
        }
        _ => false,
    }
}

// ─── managed-plugins.ts ──────────────────────────────────────────────────

/// `managedPluginDecisions(sources)` (`lib/shared/managed-plugins.ts`, CC 2.1.335):
/// the org's boolean decision per plugin, from `resolveSettings().sources`
/// (low -> high precedence). Only `source === "managed"` counts; the highest
/// managed source that sets a key wins — even with a non-boolean value, which
/// shadows lower managed sources. Only exact booleans become a decision.
pub fn managed_plugin_decisions(sources: &[Value]) -> Map<String, Value> {
    let mut out = Map::new();
    let mut seen = HashSet::new();
    for src in sources.iter().rev() {
        if src.get("source").and_then(Value::as_str) != Some("managed") {
            continue;
        }
        let Some(ep) = src
            .get("settings")
            .and_then(|s| s.get("enabledPlugins"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        for (id, value) in js::own_keys_order(ep) {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(b) = value.as_bool() {
                out.insert(id.clone(), Value::Bool(b));
            }
        }
    }
    out
}

/// `orgDecisionToggleError(pluginId, decision)` (`lib/shared/managed-plugins.ts`,
/// CC 2.1.335): the 409 message returned by `POST /api/plugins` toggle when
/// managed settings decide this plugin.
pub fn org_decision_toggle_error(plugin_id: &str, decision: bool) -> String {
    if decision {
        format!(
            "{plugin_id} is required by your organization's managed settings, so it can't be turned off here. The settings file was not changed."
        )
    } else {
        format!(
            "{plugin_id} is disabled by your organization's managed settings, so it can't be turned on here. The settings file was not changed."
        )
    }
}

/// `resolveManagedPluginDecisions(cwd)` (`lib/server/plugins.ts`, CC 2.1.335):
/// the org's on/off decision per plugin from the managed tier's `enabledPlugins`.
/// Logs a warning when `machinePolicy.didNotLoad` is non-empty.
pub fn resolve_managed_plugin_decisions(cwd: &str) -> Map<String, Value> {
    let (enabled_plugins, did_not_load) =
        crate::managed_settings::resolve_managed_enabled_plugins(cwd);
    if !did_not_load.is_empty() {
        tracing::warn!(
            target: crate::log::API,
            "[plugins] machine policy source(s) did not load ({}); managed enabledPlugins decisions may be incomplete",
            did_not_load.join(", ")
        );
    }
    let Some(ep) = enabled_plugins else {
        return Map::new();
    };
    managed_plugin_decisions(&[json!({
        "source": "managed",
        "settings": { "enabledPlugins": ep }
    })])
}

// ─── plugin-ref-lint.ts ──────────────────────────────────────────────────

/// `/^[a-zA-Z0-9][a-zA-Z0-9._-]*$/`.
fn is_plugin_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && b.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// `RESERVED_MARKETPLACE_NAMES` (compared lowercased).
const RESERVED_MARKETPLACE_NAMES: [&str; 19] = [
    "claude-code-marketplace",
    "claude-code-plugins",
    "claude-plugins-official",
    "anthropic-marketplace",
    "anthropic-plugins",
    "agent-skills",
    "anthropic-agent-skills",
    "life-sciences",
    "knowledge-work-plugins",
    "claude-for-legal",
    "claude-for-financial-services",
    "financial-services-plugins",
    "first-party-plugins",
    "claude-tag-plugins",
    "healthcare",
    "claude-community",
    "claude-plugins-community",
    "anthropic-plugin-directory",
    "claude-plugin-directory",
];

/// `RESERVED_SOURCE_NAMES`: the built-in plugin sources, refused whatever
/// the source (compared lowercased), with what each is reserved for. CC
/// 2.1.323 (main's `8abd8a01`) dropped the install-routing suffixes (`npm`,
/// `pip`, `uv`, `cargo`, `github`, `gh`) from the engine's map, so those
/// names are accepted now.
const RESERVED_SOURCE_NAMES: [(&str, &str); 5] = [
    ("inline", "--plugin-dir session plugins"),
    ("builtin", "built-in plugins"),
    ("skills-dir", "plugins auto-loaded from .claude/skills/"),
    ("synced", "plugins synced from your claude.ai account"),
    ("claude-plugin-test", "plugins loaded by claude plugin test"),
];

/// `isAnthropicsGithubSource(source)`: a `github` source whose trimmed
/// `repo` is `anthropics/<name>` (prefix case-insensitive; the name has no
/// `/`, `:` or whitespace).
fn is_anthropics_github_source(source: &Value) -> bool {
    let Some(s) = source.as_object() else {
        return false;
    };
    if s.get("source").and_then(Value::as_str) != Some("github") {
        return false;
    }
    let Some(repo) = s.get("repo").and_then(Value::as_str) else {
        return false;
    };
    let repo = js::trim(repo);
    let Some(prefix) = repo.get(..11) else {
        return false;
    };
    let rest = &repo[11..];
    prefix.eq_ignore_ascii_case("anthropics/")
        && !rest.is_empty()
        && !rest
            .chars()
            .any(|c| c == '/' || c == ':' || js::is_whitespace(c))
}

/// `lintMarketplaceName(name, source)`: why a marketplace can't be
/// registered under `name`, or `None`.
pub fn lint_marketplace_name(name: &str, source: &Value) -> Option<String> {
    let trimmed = js::trim(name);
    if trimmed.is_empty() {
        return None;
    }
    if !is_plugin_name(trimmed) || trimmed.contains("..") {
        return Some(format!(
            "“{trimmed}” can't be used as a marketplace name — plugins are installed as <plugin>@<marketplace>, so use letters, digits, “.”, “-”, or “_” (starting with a letter or digit)."
        ));
    }
    if OBJECT_PROTOTYPE_KEYS.contains(&trimmed) {
        return Some(format!(
            "“{trimmed}” is reserved by Claude Code and can't be used as a marketplace name — use another name."
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some((_, what)) = RESERVED_SOURCE_NAMES.iter().find(|(n, _)| *n == lower) {
        return Some(format!(
            "“{trimmed}” is reserved for {what} — use another name."
        ));
    }
    if RESERVED_MARKETPLACE_NAMES.contains(&lower.as_str()) && !is_anthropics_github_source(source)
    {
        return Some(format!(
            "“{trimmed}” is reserved for Anthropic's official marketplace."
        ));
    }
    None
}

/// The official marketplace's GitHub source.
pub const OFFICIAL_MARKETPLACE_REPO: &str = "anthropics/claude-plugins-official";

/// Anthropic's website hosts: the apex domains and these subdomains. Not every
/// subdomain: one such as `downloads.claude.ai` can serve a catalog.
const ANTHROPIC_WEB_APEXES: [&str; 3] = ["claude.com", "claude.ai", "anthropic.com"];
const ANTHROPIC_WEB_SUBDOMAINS: [&str; 5] = ["www", "docs", "code", "support", "help"];

/// Classification of an Anthropic web URL (plugin-ref-lint.ts:265).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnthropicUrlKind {
    Website,
    OfficialRepo,
}

/// `anthropicWebUrlKind(url)` (CC 2.1.346): a page of an Anthropic website, or
/// the official repository's HTML pages (its root, `/tree/…`, `/blob/…`
/// without `?raw=true`). `None` for anything else, raw catalog URLs included.
pub fn anthropic_web_url_kind(url: &str) -> Option<AnthropicUrlKind> {
    let parsed = url::Url::parse(js::trim(url)).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    for apex in ANTHROPIC_WEB_APEXES {
        let sub = host.strip_suffix(apex).map(|p| p.strip_suffix('.'));
        if host == apex
            || sub
                .flatten()
                .is_some_and(|s| ANTHROPIC_WEB_SUBDOMAINS.contains(&s))
        {
            return Some(AnthropicUrlKind::Website);
        }
    }
    if host != "github.com" && host != "www.github.com" {
        return None;
    }
    let path = parsed.path().to_ascii_lowercase();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let [owner, repo, rest @ ..] = segments.as_slice() else {
        return None;
    };
    if *owner != "anthropics"
        || repo.strip_suffix(".git").unwrap_or(repo) != "claude-plugins-official"
    {
        return None;
    }
    let raw = || {
        parsed
            .query_pairs()
            .find(|(k, _)| k == "raw")
            .is_some_and(|(_, v)| v == "true")
    };
    let html = match rest.first() {
        None => true,
        Some(view) => matches!(*view, "tree" | "blob") && !raw(),
    };
    html.then_some(AnthropicUrlKind::OfficialRepo)
}

/// `lintMarketplaceUrl(url)` (CC 2.1.346): why this URL can't be a
/// marketplace, or `None`.
pub fn lint_marketplace_url(url: &str) -> Option<String> {
    let trimmed = js::trim(url);
    let what = match anthropic_web_url_kind(trimmed)? {
        AnthropicUrlKind::Website => {
            "is an Anthropic website, so it can't be used as a plugin marketplace"
        }
        AnthropicUrlKind::OfficialRepo => {
            "is the official marketplace's GitHub page, not a marketplace.json URL"
        }
    };
    Some(format!(
        "{trimmed} {what}. To add the official marketplace, use the GitHub source {OFFICIAL_MARKETPLACE_REPO}."
    ))
}

// ─── marketplace-settings.ts ─────────────────────────────────────────────

/// `sourceKind(source)`: an object's string `source`.
pub fn source_kind(source: Option<&Value>) -> Option<&str> {
    source?.as_object()?.get("source")?.as_str()
}

/// `sourceLabel(source)`: a readable identifier by kind.
pub fn source_label(source: Option<&Value>) -> String {
    let Some(s) = source.and_then(Value::as_object) else {
        return source
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
    };
    let field = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or_default();
    let kind = s.get("source").and_then(Value::as_str);
    match kind {
        Some("url" | "git") => url_without_credentials(field("url")),
        Some("github") => match field("ref") {
            "" => field("repo").to_owned(),
            r => format!("{}@{r}", field("repo")),
        },
        Some("npm") => match field("version") {
            "" => field("package").to_owned(),
            v => format!("{}@{v}", field("package")),
        },
        Some("file" | "directory") => field("path").to_owned(),
        Some("hostPattern") => field("hostPattern").to_owned(),
        Some("pathPattern") => field("pathPattern").to_owned(),
        Some("settings") => field("name").to_owned(),
        Some("skills-dir") => "skills-dir".into(),
        Some(other) => other.to_owned(),
        None => String::new(),
    }
}

/// `url` to show: without the user and password an `http(s)` one can hold, or
/// the password of another (`ssh://git@host` keeps its user).
pub fn url_without_credentials(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let Some(at) = rest[..end].rfind('@') else {
        return url.to_owned();
    };
    let host = &rest[at + 1..];
    let web = ["http", "https"]
        .iter()
        .any(|s| scheme.trim().eq_ignore_ascii_case(s));
    match rest[..at].split_once(':') {
        Some((user, _)) if !web && !user.is_empty() => format!("{scheme}://{user}@{host}"),
        None if !web => url.to_owned(),
        _ => format!("{scheme}://{host}"),
    }
}

/// The scopes' `pluginConfigs` as a reply carries them: of the values, only
/// those of options that an installed plugin declares and doesn't mark
/// `sensitive`. The pages show no other.
pub fn hide_option_values(scopes: &mut [Value], installed: &[Value]) {
    let shown = |id: &str, name: &str| {
        let row = installed.iter().rev().find(|row| {
            let of = row.get("source").or_else(|| row.get("name"));
            of.and_then(Value::as_str) == Some(id)
        });
        let declared = row.and_then(|r| r.get("userConfig")?.as_array());
        declared.is_some_and(|options| {
            options.iter().any(|o| {
                o.get("name").and_then(Value::as_str) == Some(name)
                    && o.get("sensitive") == Some(&Value::Bool(false))
            })
        })
    };
    for scope in scopes {
        let Some(configs) = scope
            .get_mut("pluginConfigs")
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        for (id, config) in configs {
            if let Some(options) = config.get_mut("options").and_then(Value::as_object_mut) {
                options.retain(|name, _| shown(id, name));
            }
        }
    }
}

/// `redactSource(source)`: `{kind, label, headerKeys, hasHeadersHelper,
/// legacy?}`, with header names only and no helper text.
pub fn redact_source(source: Option<&Value>) -> Map<String, Value> {
    let mut o = Map::new();
    let Some(kind) = source_kind(source) else {
        let text = source.and_then(Value::as_str);
        o.insert(
            "kind".into(),
            json!(if text.is_some() { "legacy" } else { "unknown" }),
        );
        o.insert("label".into(), json!(text.unwrap_or_default()));
        o.insert("headerKeys".into(), json!([]));
        o.insert("hasHeadersHelper".into(), json!(false));
        if text.is_some() {
            o.insert("legacy".into(), json!(true));
        }
        return o;
    };
    let s = source.and_then(Value::as_object).expect("an object source");
    let header_keys: Vec<Value> = s
        .get("headers")
        .and_then(Value::as_object)
        .map(|h| {
            js::own_keys_order(h)
                .into_iter()
                .map(|(k, _)| json!(k))
                .collect()
        })
        .unwrap_or_default();
    o.insert("kind".into(), json!(kind));
    o.insert("label".into(), json!(source_label(source)));
    o.insert("headerKeys".into(), Value::Array(header_keys));
    o.insert(
        "hasHeadersHelper".into(),
        json!(
            s.get("headersHelper")
                .and_then(Value::as_str)
                .is_some_and(|h| !h.is_empty())
        ),
    );
    o
}

fn legacy_view(label: &str) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("kind".into(), json!("legacy"));
    o.insert("label".into(), json!(label));
    o.insert("headerKeys".into(), json!([]));
    o.insert("hasHeadersHelper".into(), json!(false));
    o.insert("legacy".into(), json!(true));
    o
}

/// `readExtraMarketplaces(raw)`: the redacted `extraKnownMarketplaces`
/// views; a legacy `string[]` lists its strings as legacy entries.
pub fn read_extra_marketplaces(raw: Option<&Value>) -> Vec<Value> {
    match raw {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|label| {
                let mut o = Map::new();
                o.insert("name".into(), json!(label));
                o.extend(legacy_view(label));
                Value::Object(o)
            })
            .collect(),
        Some(Value::Object(m)) => js::own_keys_order(m)
            .into_iter()
            .map(|(name, entry)| {
                let mut o = Map::new();
                o.insert("name".into(), json!(name));
                o.extend(redact_source(
                    entry.as_object().and_then(|e| e.get("source")),
                ));
                Value::Object(o)
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `readPolicyMarketplaces(raw)`: an array's redacted sources; a legacy
/// `true` is one legacy entry.
pub fn read_policy_marketplaces(raw: Option<&Value>) -> Vec<Value> {
    match raw {
        Some(Value::Array(items)) => items
            .iter()
            .map(|s| Value::Object(redact_source(Some(s))))
            .collect(),
        Some(Value::Bool(true)) => vec![Value::Object(legacy_view("true"))],
        _ => Vec::new(),
    }
}

/// `validateAddSource(source)`: only `github` (`owner/repo`, no wildcard)
/// and `url` (`http(s)://…`) sources can be added here.
pub fn validate_add_source(source: &Value) -> std::result::Result<(), String> {
    let field = |k: &str| source.get(k).and_then(Value::as_str);
    match source_kind(Some(source)) {
        Some("github") => {
            // `/^[^/\s]+\/[^/\s*]+$/`
            let ok = field("repo")
                .and_then(|r| r.split_once('/'))
                .is_some_and(|(owner, name)| {
                    !owner.is_empty()
                        && !name.is_empty()
                        && !owner.chars().any(js::is_whitespace)
                        && !name
                            .chars()
                            .any(|c| c == '/' || c == '*' || js::is_whitespace(c))
                });
            if ok {
                Ok(())
            } else {
                Err("GitHub source needs an owner/repo (no wildcard).".into())
            }
        }
        Some("url") => {
            let http = |u: &&str| u.starts_with("http://") || u.starts_with("https://");
            let Some(url) = field("url").filter(http) else {
                return Err("URL source needs an http(s) marketplace.json URL.".into());
            };
            lint_marketplace_url(url).map_or(Ok(()), Err)
        }
        _ => Err("Unsupported source kind for add; edit settings.json directly.".into()),
    }
}

/// `addExtraMarketplace(raw, name, source)` (the pure one): the next
/// `extraKnownMarketplaces` with `{source}` under the trimmed name, or why
/// not.
pub fn add_extra_entry(
    raw: Option<&Value>,
    name: &str,
    source: &Value,
) -> std::result::Result<Map<String, Value>, String> {
    let trimmed = js::trim(name);
    if trimmed.is_empty() {
        return Err("A marketplace name is required.".into());
    }
    if let Some(lint) = lint_marketplace_name(trimmed, source) {
        return Err(lint);
    }
    if matches!(raw, Some(Value::Array(_))) {
        return Err(
            "Legacy string entries are present — remove them before adding named marketplaces."
                .into(),
        );
    }
    validate_add_source(source)?;
    let mut base = raw.and_then(Value::as_object).cloned().unwrap_or_default();
    if base.contains_key(trimmed) {
        return Err(format!(
            "A marketplace named \"{trimmed}\" already exists — remove it first."
        ));
    }
    base.insert(trimmed.to_owned(), json!({ "source": source }));
    Ok(base)
}

/// `removeExtraMarketplace(raw, name)` (the pure one): the next value, or
/// `None` when it's empty (or wasn't an array or object).
pub fn remove_extra_entry(raw: Option<&Value>, name: &str) -> Option<Value> {
    match raw? {
        Value::Array(items) => {
            let next: Vec<Value> = items
                .iter()
                .filter(|x| x.as_str() != Some(name))
                .cloned()
                .collect();
            (!next.is_empty()).then_some(Value::Array(next))
        }
        Value::Object(m) => {
            let mut next = m.clone();
            js_delete(&mut next, name);
            (!next.is_empty()).then_some(Value::Object(next))
        }
        _ => None,
    }
}

/// `removePolicyMarketplace(raw, index)`: the array without the entry at
/// `index` (compared as a JS number), or `None` when empty or not an array.
pub fn remove_policy_entry(raw: Option<&Value>, index: f64) -> Option<Value> {
    let items = raw?.as_array()?;
    let next: Vec<Value> = items
        .iter()
        .enumerate()
        .filter(|(i, _)| *i as f64 != index)
        .map(|(_, v)| v.clone())
        .collect();
    (!next.is_empty()).then_some(Value::Array(next))
}

/// `PolicyEntryExpectation` (`lib/shared/marketplace-settings.ts`, CC 2.1.330):
/// the redacted entry the browser showed when Remove was pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyEntryExpectation {
    pub kind: String,
    pub label: String,
    pub header_keys: Option<Vec<String>>,
    pub has_headers_helper: Option<bool>,
}

/// `policyEntryMatches(raw, index, expected)` (CC 2.1.330): true only when
/// the entry at `index` in `readPolicyMarketplaces(raw)` still has the
/// redacted view the user clicked on.
pub fn policy_entry_matches(
    raw: Option<&Value>,
    index: f64,
    expected: &PolicyEntryExpectation,
) -> bool {
    if !index.is_finite() || index < 0.0 || index.fract() != 0.0 {
        return false;
    }
    let views = read_policy_marketplaces(raw);
    let Some(view) = views.get(index as usize).and_then(Value::as_object) else {
        return false;
    };
    if view.get("kind").and_then(Value::as_str) != Some(expected.kind.as_str())
        || view.get("label").and_then(Value::as_str) != Some(expected.label.as_str())
    {
        return false;
    }
    if let Some(exp_keys) = &expected.header_keys {
        let view_keys: Vec<&str> = view
            .get("headerKeys")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if exp_keys.join("\n") != view_keys.join("\n") {
            return false;
        }
    }
    if let Some(exp_helper) = expected.has_headers_helper
        && view.get("hasHeadersHelper").and_then(Value::as_bool) != Some(exp_helper)
    {
        return false;
    }
    true
}

// ─── plugins.ts ──────────────────────────────────────────────────────────

/// `listAll(cwd)`: each scope's `PluginsByScope`, user, project, local. A
/// file that doesn't parse is listed empty with its `parseError`; any other
/// read failure (or a `TypeError` on an odd file) fails the whole list.
pub fn list_all(cwd: &str) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for (scope, scope_name) in SCOPES {
        let settings = match Settings::read(scope, cwd) {
            Ok(s) => s,
            Err(PluginsError::Settings(SettingsError::Parse { path, reason })) => {
                out.push(json!({
                    "scope": scope_name,
                    "path": path,
                    "enabledPlugins": {},
                    "extraKnownMarketplaces": [],
                    "strictKnownMarketplaces": [],
                    "blockedMarketplaces": [],
                    "legacyExtra": false,
                    "pluginConfigs": {},
                    "parseError": reason,
                }));
                continue;
            }
            Err(e) => return Err(e),
        };
        let ep = settings.get("enabledPlugins")?;
        let extra = settings.aliased("extraKnownMarketplaces", "additionalMarketplaces")?;
        let strict = settings.aliased("strictKnownMarketplaces", "allowedMarketplaces")?;
        let blocked = settings.get("blockedMarketplaces")?;
        let configs = settings.get("pluginConfigs")?;
        let object_or_empty = |v: Option<&Value>| match v {
            Some(v @ (Value::Object(_) | Value::Array(_))) => v.clone(),
            _ => json!({}),
        };
        out.push(json!({
            "scope": scope_name,
            "path": settings::path_for(scope, cwd).to_string_lossy(),
            "enabledPlugins": object_or_empty(ep),
            "extraKnownMarketplaces": read_extra_marketplaces(extra),
            "strictKnownMarketplaces": read_policy_marketplaces(strict),
            "blockedMarketplaces": read_policy_marketplaces(blocked),
            "legacyExtra": matches!(extra, Some(Value::Array(_))),
            "pluginConfigs": object_or_empty(configs),
        }));
    }
    Ok(out)
}

/// `fs.readFile(path, "utf8")` + `JSON.parse`: the value twice, as
/// [`js::json_parse`] and as [`db_agents::json_parse`] (infinities kept);
/// `None` when either step throws.
fn read_json(path: &str) -> Option<(Value, Value)> {
    let bytes = node_fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let plain = js::json_parse(&text).ok()?;
    let twin = db_agents::json_parse(&text).ok()?;
    Some((plain, twin))
}

/// `readPluginManifest(base, dir)`: `.claude-plugin/plugin.json`, else
/// `plugin.json`, under `path.resolve(base, dir)` (which must be `base` or
/// below it, compared as strings): the first that parses to an object or
/// array.
fn read_plugin_manifest(base: &str, dir: &str) -> Option<(Value, Value)> {
    let resolved = node_path::resolve(&[base, dir]);
    if resolved != base && !resolved.starts_with(&format!("{base}/")) {
        return None;
    }
    [".claude-plugin/plugin.json", "plugin.json"]
        .iter()
        .find_map(|rel| {
            read_json(&node_path::join(&[&resolved, rel]))
                .filter(|(v, _)| v.is_object() || v.is_array())
        })
}

/// `pluginHasCommandHooks(root, manifest)` (CC 2.1.336): best-effort check
/// whether the plugin at `root` ships at least one `type: "command"` hook,
/// checking inline `manifest.hooks`, any hook files it names (string or array
/// of strings), and the conventional `hooks/hooks.json`. Every file is
/// guarded to stay inside `root`.
fn plugin_has_command_hooks(root: &str, manifest: Option<&Value>) -> bool {
    let declared = manifest.and_then(|m| m.get("hooks"));
    if let Some(d @ (Value::Object(_) | Value::Array(_))) = declared
        && hooks_have_command(d)
    {
        return true;
    }
    let mut rels: Vec<&str> = vec!["hooks/hooks.json"];
    if let Some(s) = declared.and_then(Value::as_str) {
        rels.push(s);
    } else if let Some(arr) = declared.and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                rels.push(s);
            }
        }
    }
    let prefix = format!("{root}/");
    for rel in rels {
        let target = node_path::resolve(&[root, rel]);
        if !target.starts_with(&prefix) {
            continue;
        }
        let Ok(bytes) = node_fs::read(&target) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let stripped = text.strip_prefix('\u{feff}').unwrap_or(&text);
        if let Ok(parsed) = js::json_parse(stripped)
            && hooks_have_command(&parsed)
        {
            return true;
        }
    }
    false
}

/// `enrichInstalled(raw)`: the `plugins` of a `reload_plugins` reply with a
/// non-empty string `name`, as `{name, path?, source?, version?,
/// description?, displayName?, userConfig?, hasCommandHooks?}`; the
/// description, display name and option schema fall back to the plugin's own
/// `plugin.json` at `path`.
pub fn enrich_installed(raw: &[Value]) -> Vec<Value> {
    let str_field = |o: &Map<String, Value>, k: &str| {
        o.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let mut out = Vec::new();
    for item in raw {
        let Some(o) = item.as_object() else { continue };
        let Some(name) = str_field(o, "name") else {
            continue;
        };
        let path = str_field(o, "path");
        let manifest = path.as_deref().and_then(|p| read_plugin_manifest(p, "."));
        let meta = merge_plugin_meta(Some(item), manifest.as_ref().map(|(m, _)| m));
        let user_config = manifest
            .as_ref()
            .map(|(m, twin)| parse_user_config(m, twin))
            .unwrap_or_default();
        let has_command_hooks = match (path.as_deref(), !user_config.is_empty()) {
            (Some(p), true) => {
                let root = node_path::resolve(&[p]);
                plugin_has_command_hooks(&root, manifest.as_ref().map(|(m, _)| m))
            }
            _ => false,
        };
        let mut row = Map::new();
        row.insert("name".into(), json!(name));
        for (k, v) in [
            ("path", path),
            ("source", str_field(o, "source")),
            ("version", str_field(o, "version")),
            ("description", meta.description),
            ("displayName", meta.display_name),
        ] {
            if let Some(v) = v {
                row.insert(k.into(), json!(v));
            }
        }
        if !user_config.is_empty() {
            row.insert("userConfig".into(), Value::Array(user_config));
        }
        if has_command_hooks {
            row.insert("hasCommandHooks".into(), Value::Bool(true));
        }
        out.push(Value::Object(row));
    }
    out
}

/// `setPluginOptionValue(scope, cwd, pluginId, name, value)`: set (or,
/// with `None`, clear) one option under `pluginConfigs`.
pub fn set_plugin_option_value(
    scope: Scope,
    cwd: &str,
    plugin_id: &str,
    name: &str,
    value: Option<&Value>,
) -> Result<()> {
    settings::with_settings_lock(scope, cwd, || {
        let settings = Settings::read(scope, cwd)?;
        let mut next = settings.spread();
        let configs = settings.get("pluginConfigs")?;
        match set_plugin_option(configs, plugin_id, name, value) {
            None => js_delete(&mut next, "pluginConfigs"),
            Some(updated) => js_set(&mut next, "pluginConfigs", Value::Object(updated)),
        }
        settings::write_settings(scope, cwd, &next)?;
        Ok(())
    })
}

/// `setEnabled(scope, cwd, pluginId, enabled)`: `enabledPlugins[pluginId]
/// = true`, or delete it; an emptied map drops `enabledPlugins`. The key is
/// `String(pluginId)`, which can throw.
pub fn set_enabled(scope: Scope, cwd: &str, plugin_id: &Value, enabled: bool) -> Result<()> {
    settings::with_settings_lock(scope, cwd, || {
        let settings = Settings::read(scope, cwd)?;
        let mut ep = match settings.get("enabledPlugins")? {
            Some(v @ (Value::Object(_) | Value::Array(_))) => settings::spread(v),
            _ => Map::new(),
        };
        let key = property_key(plugin_id)?;
        if enabled {
            js_set(&mut ep, &key, Value::Bool(true));
        } else {
            js_delete(&mut ep, &key);
        }
        let mut next = settings.spread();
        if ep.is_empty() {
            js_delete(&mut next, "enabledPlugins");
        } else {
            next.insert("enabledPlugins".into(), Value::Object(ep));
        }
        settings::write_settings(scope, cwd, &next)?;
        Ok(())
    })
}

/// One `listAvailable` row, with the install count it sorts by.
struct Available {
    row: Value,
    name: String,
    installs: Option<f64>,
}

/// `readInstallCounts()`: `counts[].plugin` → `counts[].unique_installs`
/// (later rows win); empty when the file is missing or odd.
fn read_install_counts(claude_home: &str) -> Vec<(String, f64)> {
    let path = node_path::join(&[claude_home, "plugins", "install-counts-cache.json"]);
    let Some((plain, twin)) = read_json(&path) else {
        return Vec::new();
    };
    let (Some(rows), Some(twins)) = (
        plain.get("counts").and_then(Value::as_array),
        twin.get("counts").and_then(Value::as_array),
    ) else {
        return Vec::new();
    };
    let mut out: Vec<(String, f64)> = Vec::new();
    for (c, t) in rows.iter().zip(twins) {
        let Some(plugin) = c.get("plugin").and_then(Value::as_str) else {
            continue;
        };
        let Some(n) = c
            .get("unique_installs")
            .and_then(Value::as_f64)
            .or_else(|| t.get("unique_installs").and_then(db_agents::infinity))
        else {
            continue;
        };
        match out.iter_mut().find(|(p, _)| p == plugin) {
            Some(slot) => slot.1 = n,
            None => out.push((plugin.to_owned(), n)),
        }
    }
    out
}

/// `listAvailable()`: every plugin of every cloned marketplace under
/// `homedir()/.claude/plugins/marketplaces`, most installs first (no count
/// sorts as -1), then by `localeCompare` of the name, ties in directory
/// order. No marketplaces dir is `[]`; another `readdir` failure throws.
pub fn list_available() -> Result<Vec<Value>> {
    list_available_in(&paths::claude_home().to_string_lossy())
}

/// [`list_available`] for a given `homedir()/.claude`.
pub fn list_available_in(claude_home: &str) -> Result<Vec<Value>> {
    let root = node_path::join(&[claude_home, "plugins", "marketplaces"]);
    let entries = match fs_list::read_dir(&root) {
        Ok(e) => e,
        Err(e) if fs_list::error_code(&e) == Some("ENOENT") => return Ok(Vec::new()),
        Err(e) => {
            return Err(node_fs::uv_exception(&e, "scandir", Some(root.as_ref()), None).into());
        }
    };
    let counts = read_install_counts(claude_home);
    let mut out: Vec<Available> = Vec::new();
    for entry in entries {
        if entry.kind != DirentKind::Dir {
            continue;
        }
        let dir = node_path::join(&[&root, &entry.name]);
        let manifest_path = node_path::join(&[&dir, ".claude-plugin", "marketplace.json"]);
        let Some((manifest, _)) = read_json(&manifest_path) else {
            continue;
        };
        let Some(plugins) = manifest.get("plugins").and_then(Value::as_array) else {
            continue;
        };
        for p in plugins {
            let Some(name) = p
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty())
            else {
                continue;
            };
            let reference = format!("{name}@{}", entry.name);
            let mut meta = merge_plugin_meta(Some(p), None);
            if (meta.description.is_none() || meta.display_name.is_none())
                && let Some(subdir) = plugin_subdir_from_source(p.get("source"))
                && let Some((m, _)) = read_plugin_manifest(&dir, &subdir)
            {
                meta = merge_plugin_meta(Some(p), Some(&m));
            }
            let installs = counts
                .iter()
                .find(|(plugin, _)| *plugin == reference)
                .map(|(_, n)| *n);
            let mut row = Map::new();
            row.insert("marketplace".into(), json!(entry.name));
            row.insert("name".into(), json!(name));
            if let Some(d) = meta.display_name {
                row.insert("displayName".into(), json!(d));
            }
            if let Some(d) = meta.description {
                row.insert("description".into(), json!(d));
            }
            if let Some(a @ (Value::String(_) | Value::Object(_) | Value::Array(_))) =
                p.get("author")
            {
                row.insert("author".into(), a.clone());
            }
            for k in ["category", "homepage"] {
                if let Some(v) = p.get(k).filter(|v| v.is_string()) {
                    row.insert(k.into(), v.clone());
                }
            }
            if let Some(n) = installs {
                row.insert("installs".into(), crate::js_num(n));
            }
            out.push(Available {
                row: Value::Object(row),
                name: name.to_owned(),
                installs,
            });
        }
    }
    out.sort_by(|a, b| {
        let (ai, bi) = (a.installs.unwrap_or(-1.0), b.installs.unwrap_or(-1.0));
        if ai != bi {
            return bi.partial_cmp(&ai).unwrap_or(Ordering::Equal);
        }
        crate::collate::locale_compare(&a.name, &b.name)
    });
    Ok(out.into_iter().map(|a| a.row).collect())
}

/// `addExtraMarketplace(scope, cwd, name, source)`: `Ok(Err(why))` when the
/// add is refused (nothing written). The value goes under the canonical key
/// and the alias is dropped.
pub fn add_extra_marketplace(
    scope: Scope,
    cwd: &str,
    name: &str,
    source: &Value,
) -> Result<std::result::Result<(), String>> {
    settings::with_settings_lock(scope, cwd, || {
        let settings = Settings::read(scope, cwd)?;
        let raw = settings.aliased("extraKnownMarketplaces", "additionalMarketplaces")?;
        let value = match add_extra_entry(raw, name, source) {
            Ok(v) => v,
            Err(why) => return Ok(Err(why)),
        };
        let mut next = settings.spread();
        js_delete(&mut next, "additionalMarketplaces");
        next.insert("extraKnownMarketplaces".into(), Value::Object(value));
        settings::write_settings(scope, cwd, &next)?;
        Ok(Ok(()))
    })
}

/// `removeExtraMarketplace(scope, cwd, name)`: always rewrites the file,
/// with the alias moved to the canonical key.
pub fn remove_extra_marketplace(scope: Scope, cwd: &str, name: &str) -> Result<()> {
    settings::with_settings_lock(scope, cwd, || {
        let settings = Settings::read(scope, cwd)?;
        let raw = settings.aliased("extraKnownMarketplaces", "additionalMarketplaces")?;
        let value = remove_extra_entry(raw, name);
        let mut next = settings.spread();
        js_delete(&mut next, "additionalMarketplaces");
        match value {
            None => js_delete(&mut next, "extraKnownMarketplaces"),
            Some(v) => {
                next.insert("extraKnownMarketplaces".into(), v);
            }
        }
        settings::write_settings(scope, cwd, &next)?;
        Ok(())
    })
}

/// Which policy list `removePolicyMarketplaceEntry` edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyList {
    Strict,
    Blocked,
}

/// `removePolicyMarketplaceEntry(scope, cwd, list, index, expected?)`.
/// With `expected` (CC 2.1.330), removes only when the entry at `index` still
/// matches; otherwise writes nothing and returns `Ok(false)`.
pub fn remove_policy_marketplace_entry(
    scope: Scope,
    cwd: &str,
    list: PolicyList,
    index: f64,
    expected: Option<&PolicyEntryExpectation>,
) -> Result<bool> {
    settings::with_settings_lock(scope, cwd, || {
        let settings = Settings::read(scope, cwd)?;
        let mut next = settings.spread();
        let current = match list {
            PolicyList::Strict => {
                settings.aliased("strictKnownMarketplaces", "allowedMarketplaces")?
            }
            PolicyList::Blocked => settings.get("blockedMarketplaces")?,
        };
        if let Some(exp) = expected
            && !policy_entry_matches(current, index, exp)
        {
            return Ok(false);
        }
        let value = remove_policy_entry(current, index);
        let key = match list {
            PolicyList::Strict => {
                js_delete(&mut next, "allowedMarketplaces");
                "strictKnownMarketplaces"
            }
            PolicyList::Blocked => "blockedMarketplaces",
        };
        match value {
            None => js_delete(&mut next, key),
            Some(v) => {
                next.insert(key.into(), v);
            }
        }
        settings::write_settings(scope, cwd, &next)?;
        Ok(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shown_url_has_no_credentials() {
        for (url, shown) in [
            ("https://user:marker@host/x?a=b", "https://host/x?a=b"),
            ("HTTP://marker@host", "HTTP://host"),
            ("https://u:mar@ker@host/x", "https://host/x"),
            ("https://host/a@b", "https://host/a@b"),
            ("ssh://git@host/o/r.git", "ssh://git@host/o/r.git"),
            ("ssh://git:marker@host/r", "ssh://git@host/r"),
            ("git@host:o/r.git", "git@host:o/r.git"),
            ("", ""),
        ] {
            assert_eq!(url_without_credentials(url), shown);
        }
        let source = json!({"source": "url", "url": "https://user:marker@host/x"});
        assert_eq!(source_label(Some(&source)), "https://host/x");
    }

    #[test]
    fn a_reply_has_only_the_option_values_a_page_shows() {
        let config = json!({"options": {"level": "low", "token": "marker", "old": "marker"}});
        let mut scopes = vec![
            json!({"pluginConfigs": {"a@m": config, "b@m": config, "c@m": {"other": 1}}}),
            json!({"pluginConfigs": {}}),
        ];
        let installed = [json!({"name": "a", "source": "a@m", "userConfig": [
            {"name": "level", "sensitive": false},
            {"name": "token", "sensitive": true},
        ]})];
        hide_option_values(&mut scopes, &installed);
        assert_eq!(
            scopes[0]["pluginConfigs"],
            json!({"a@m": {"options": {"level": "low"}}, "b@m": {"options": {}}, "c@m": {"other": 1}})
        );
    }

    /// GF124: a page of an Anthropic website is no marketplace.
    #[test]
    fn an_anthropic_page_is_refused_as_a_marketplace() {
        let add = |url: &str| validate_add_source(&json!({"source": "url", "url": url}));
        let official = "To add the official marketplace, use the GitHub source anthropics/claude-plugins-official.";
        assert_eq!(
            add("https://claude.com/plugins"),
            Err(format!(
                "https://claude.com/plugins is an Anthropic website, so it can't be used as a plugin marketplace. {official}"
            ))
        );
        let repo = "https://github.com/anthropics/claude-plugins-official";
        for page in [repo.to_owned(), format!("{repo}/tree/main")] {
            assert_eq!(
                add(&page),
                Err(format!(
                    "{page} is the official marketplace's GitHub page, not a marketplace.json URL. {official}"
                ))
            );
        }
        for url in [
            "https://raw.githubusercontent.com/anthropics/claude-plugins-official/main/.claude-plugin/marketplace.json",
            "https://downloads.claude.ai/marketplace.json",
            "https://github.com/anthropics/claude-plugins-official/blob/main/m.json?raw=true",
            "https://claude.com@example.org/marketplace.json",
            "https://claude.com.example.org/marketplace.json",
        ] {
            assert_eq!(add(url), Ok(()), "{url}");
        }
    }

    #[test]
    fn proto_assignment_adds_no_key() {
        let mut m = Map::new();
        js_set(&mut m, "__proto__", json!({"a": 1}));
        assert!(m.is_empty());
        m.insert("__proto__".into(), json!(1));
        js_set(&mut m, "__proto__", json!(2));
        assert_eq!(Value::Object(m), json!({"__proto__": 2}));
    }

    #[test]
    fn property_keys() {
        let inf = db_agents::json_parse("[1e400,-1e400]").unwrap();
        assert_eq!(property_key(&inf[0]).unwrap(), "Infinity");
        assert_eq!(property_key(&inf[1]).unwrap(), "-Infinity");
        assert_eq!(property_key(&inf).unwrap(), "Infinity,-Infinity");
        assert_eq!(property_key(&json!([1, null, [2, "x"]])).unwrap(), "1,,2,x");
        assert!(property_key(&json!([{"toString": 1}])).is_err());
        assert_eq!(
            property_key(&json!({"valueOf": 1})).unwrap(),
            "[object Object]"
        );
    }

    /// CC 2.1.323 (main's `8abd8a01`, plugin-ref-lint.ts
    /// `RESERVED_SOURCE_NAMES`): the install-routing suffixes are marketplace
    /// names like any other; the built-in source names stay refused, in any
    /// case and even from an `anthropics/` repo.
    #[test]
    fn only_built_in_source_names_are_reserved() {
        let someone = json!({"source": "github", "repo": "o/r"});
        for name in ["npm", "pip", "uv", "cargo", "github", "gh", "GitHub", "NPM"] {
            assert_eq!(lint_marketplace_name(name, &someone), None, "{name}");
            assert!(add_extra_entry(None, name, &someone).is_ok(), "{name}");
        }
        let anthropics = json!({"source": "github", "repo": "anthropics/x"});
        for name in [
            "inline",
            "builtin",
            "skills-dir",
            "synced",
            "claude-plugin-test",
        ] {
            for name in [name.to_owned(), name.to_ascii_uppercase()] {
                let lint = lint_marketplace_name(&name, &anthropics).unwrap();
                assert!(
                    lint.starts_with(&format!("“{name}” is reserved for ")),
                    "{lint}"
                );
            }
        }
    }

    #[test]
    fn managed_plugin_decisions_precedence_and_filtering() {
        let sources = vec![
            json!({"source": "userSettings", "settings": {"enabledPlugins": {"a@m": true}}}),
            json!({"source": "projectSettings", "settings": {"enabledPlugins": {"b@m": false}}}),
            json!({"source": "localSettings", "settings": {"enabledPlugins": {"c@m": true}}}),
            json!({"source": "flag", "settings": {"enabledPlugins": {"d@m": true}}}),
            json!({"source": "managed", "settings": {"enabledPlugins": {"e@m": true, "f@m": false, "g@m": true, "h@m": ["1.0.0"], "i@m": {}}}}),
            json!({"source": "managed", "settings": {"enabledPlugins": {"e@m": false, "g@m": ["2.0.0"]}}}),
        ];
        assert_eq!(
            Value::Object(managed_plugin_decisions(&sources)),
            json!({"e@m": false, "f@m": false})
        );
        assert_eq!(Value::Object(managed_plugin_decisions(&[])), json!({}));
        assert_eq!(
            Value::Object(managed_plugin_decisions(&[
                json!({"source": "managed"}),
                json!({"source": "managed", "settings": {"enabledPlugins": ["x"]}}),
                json!({"source": "managed", "settings": {"enabledPlugins": null}}),
            ])),
            json!({})
        );
        assert!(
            org_decision_toggle_error("p@m", true)
                .starts_with("p@m is required by your organization's managed settings")
        );
        assert!(
            org_decision_toggle_error("p@m", false)
                .starts_with("p@m is disabled by your organization's managed settings")
        );
    }

    #[test]
    fn managed_enabled_plugins_reads_file_tier_and_drop_ins() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("managed-settings.json"),
            r#"{"enabledPlugins":{"req@m":true,"off@m":false}}"#,
        )
        .unwrap();
        std::fs::create_dir(dir.path().join("managed-settings.d")).unwrap();
        std::fs::write(
            dir.path().join("managed-settings.d/10-override.json"),
            r#"{"enabledPlugins":{"req@m":false,"added@m":true}}"#,
        )
        .unwrap();
        let os = crate::managed_settings::OsPolicy::default();
        let tier = crate::managed_settings::file_tier(&os, dir.path(), None);
        let (ep, did_not_load) = crate::managed_settings::managed_enabled_plugins(&os, &tier);
        assert!(did_not_load.is_empty());
        let decisions = managed_plugin_decisions(&[json!({
            "source": "managed",
            "settings": { "enabledPlugins": ep.unwrap() }
        })]);
        assert_eq!(
            Value::Object(decisions),
            json!({"req@m": false, "off@m": false, "added@m": true})
        );
    }

    #[test]
    fn hooks_have_command_and_enrich_installed_has_command_hooks() {
        assert!(hooks_have_command(&json!({
            "hooks": {
                "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "echo hi"}]}]
            }
        })));
        assert!(!hooks_have_command(&json!({
            "hooks": {
                "PreToolUse": [{"hooks": [{"type": "http", "url": "https://example.com"}]}]
            }
        })));
        // Depth cap: 7 levels deep is past HOOK_WALK_MAX_DEPTH (6).
        let deep = json!({"a": {"b": {"c": {"d": {"e": {"f": {"g": {"type": "command", "command": "x"}}}}}}}});
        assert!(!hooks_have_command(&deep));

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();

        // 1. Plugin with userConfig + BOM-prefixed hooks/hooks.json command hook.
        let p_hooks = root.join("p-hooks");
        std::fs::create_dir_all(p_hooks.join(".claude-plugin")).unwrap();
        std::fs::create_dir_all(p_hooks.join("hooks")).unwrap();
        std::fs::write(
            p_hooks.join(".claude-plugin/plugin.json"),
            r#"{"userConfig":{"mode":{"options":["a"],"default":"a"}}}"#,
        )
        .unwrap();
        std::fs::write(
            p_hooks.join("hooks/hooks.json"),
            "\u{feff}{\"hooks\":{\"Stop\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"./run.sh\"}]}]}}",
        )
        .unwrap();

        // 2. Plugin with userConfig + inline hooks mixed inside an array.
        let p_inline = root.join("p-inline");
        std::fs::create_dir_all(p_inline.join(".claude-plugin")).unwrap();
        std::fs::write(
            p_inline.join(".claude-plugin/plugin.json"),
            r#"{"userConfig":{"x":{"type":"string"}},"hooks":["missing.json",{"PreToolUse":[{"hooks":[{"type":"command","command":"true"}]}]}]}"#,
        )
        .unwrap();

        // 3. Plugin with userConfig + traversal hook path (must be ignored).
        std::fs::write(
            root.join("outside.json"),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"evil"}]}]}}"#,
        )
        .unwrap();
        let p_escape = root.join("p-escape");
        std::fs::create_dir_all(p_escape.join(".claude-plugin")).unwrap();
        std::fs::write(
            p_escape.join(".claude-plugin/plugin.json"),
            r#"{"userConfig":{"x":{"type":"string"}},"hooks":"../outside.json"}"#,
        )
        .unwrap();

        // 4. Plugin WITHOUT userConfig + command hook (hasCommandHooks omitted).
        let p_no_cfg = root.join("p-no-cfg");
        std::fs::create_dir_all(p_no_cfg.join("hooks")).unwrap();
        std::fs::write(
            p_no_cfg.join("hooks/hooks.json"),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"./run.sh"}]}]}}"#,
        )
        .unwrap();

        let enriched = enrich_installed(&[
            json!({"name": "p-hooks", "path": p_hooks.to_str().unwrap()}),
            json!({"name": "p-inline", "path": p_inline.to_str().unwrap()}),
            json!({"name": "p-escape", "path": p_escape.to_str().unwrap()}),
            json!({"name": "p-no-cfg", "path": p_no_cfg.to_str().unwrap()}),
        ]);
        assert_eq!(enriched[0].get("hasCommandHooks"), Some(&json!(true)));
        assert_eq!(enriched[1].get("hasCommandHooks"), Some(&json!(true)));
        assert_eq!(enriched[2].get("hasCommandHooks"), None);
        assert_eq!(enriched[3].get("hasCommandHooks"), None);
    }

    #[test]
    fn policy_entry_matching_and_stale_removal() {
        let a = json!({"source": "github", "repo": "acme/a"});
        let b =
            json!({"source": "github", "repo": "acme/b", "headers": {"Authorization": "Bearer s"}});
        let c = json!({"source": "url", "url": "https://example.com/marketplace.json"});
        let list = json!([a, b, c]);

        let exp_b = PolicyEntryExpectation {
            kind: "github".into(),
            label: "acme/b".into(),
            header_keys: Some(vec!["Authorization".into()]),
            has_headers_helper: Some(false),
        };
        assert!(policy_entry_matches(Some(&list), 1.0, &exp_b));
        assert!(!policy_entry_matches(Some(&list), 0.0, &exp_b));
        assert!(!policy_entry_matches(Some(&list), -1.0, &exp_b));
        assert!(!policy_entry_matches(Some(&list), 1.5, &exp_b));
        assert!(!policy_entry_matches(Some(&list), f64::INFINITY, &exp_b));

        // Different headerKeys -> mismatch; omitted headerKeys -> match.
        let exp_b_no_headers = PolicyEntryExpectation {
            kind: "github".into(),
            label: "acme/b".into(),
            header_keys: Some(vec![]),
            has_headers_helper: None,
        };
        assert!(!policy_entry_matches(Some(&list), 1.0, &exp_b_no_headers));
        let exp_b_loose = PolicyEntryExpectation {
            kind: "github".into(),
            label: "acme/b".into(),
            header_keys: None,
            has_headers_helper: None,
        };
        assert!(policy_entry_matches(Some(&list), 1.0, &exp_b_loose));

        // Legacy boolean row.
        assert!(policy_entry_matches(
            Some(&json!(true)),
            0.0,
            &PolicyEntryExpectation {
                kind: "legacy".into(),
                label: "true".into(),
                header_keys: None,
                has_headers_helper: None,
            }
        ));

        // End-to-end remove_policy_marketplace_entry: repeat is a no-op.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        let file = root.join(".claude/settings.json");
        std::fs::write(&file, json!({"blockedMarketplaces": [a, b, c]}).to_string()).unwrap();
        let cwd = root.to_str().unwrap();

        assert!(
            remove_policy_marketplace_entry(
                Scope::Project,
                cwd,
                PolicyList::Blocked,
                1.0,
                Some(&exp_b)
            )
            .unwrap()
        );
        let after_first: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(after_first["blockedMarketplaces"], json!([a, c]));

        // Second click at index 1 (now holding C) returns Ok(false) and leaves file untouched.
        assert!(
            !remove_policy_marketplace_entry(
                Scope::Project,
                cwd,
                PolicyList::Blocked,
                1.0,
                Some(&exp_b)
            )
            .unwrap()
        );
        let after_second: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(after_second["blockedMarketplaces"], json!([a, c]));
    }
}
