//! MCP server config files: port of `lib/server/mcp.ts` (`listConfigured`,
//! `upsertServer`, `removeServer`, `findConfigWhitespaceWarnings`), behind
//! `GET/POST /api/mcp` and `DELETE /api/mcp/[name]`.
//!
//! Where a scope's servers live:
//! * user: `mcpServers` in `homedir()/.claude/settings.json` (read and
//!   written), then `homedir()/.claude/mcp.json` (read only; a name the
//!   settings file already has is skipped);
//! * project: `mcpServers` in `<cwd>/.mcp.json`;
//! * local: `mcpServers` in `<cwd>/.claude/settings.local.json`.
//!
//! The files are parsed as `JSON.parse` reads them (any JSON value, lossy
//! UTF-8, a leading BOM is a syntax error) and rewritten as
//! `JSON.stringify(value, null, 2) + "\n"`, so numbers, key order, lone
//! surrogates ([`js_string`] stand-ins in memory, escapes in a file or an
//! answer) and the untouched rest of the file come out as the TS writes
//! them. A `.mcp.json` that is empty or only whitespace counts as missing; an empty settings
//! file doesn't parse. Both writers save through a temp file and a rename
//! (CC 2.1.319, main's `d2955de1`), written through a symlink and keeping
//! the file's mode: the settings files with [`settings::write_settings`], a
//! `.mcp.json` with [`atomic_write::save`] (`writeJson`), so a failed save
//! leaves the old file whole.
//!
//! An add or a remove is a read-modify-write of one file, so it takes that
//! file's settings lock (CC 2.1.318 and 2.1.330,
//! [`settings::with_settings_file_lock`]): neither an overlapping add nor
//! any other save of the same settings file can drop its server, or be
//! dropped by it. The lock is in-process, as in TS: it can't stop the CLI
//! writing the file between our read and write.
//!
//! The odd shapes follow the JS the TS runs on them: `name in servers`
//! also finds `Object.prototype` (and, for an array, `Array.prototype`)
//! names, so deleting `toString` rewrites the file and reports success;
//! deleting an array index leaves a hole (`null`); a string `mcpServers`
//! spreads into one entry per UTF-16 unit; and where JS throws a
//! `TypeError` (`in` on a primitive, a property set on a primitive file,
//! a `null` settings file) the call fails ([`McpConfigError::Type`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;

use claudius_agent::js;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::claude_global_config;
use crate::node_fs::{self, NodeError};
use crate::settings::{self, Scope};
use crate::settings_load_error::{file_parse_reason, file_parse_reason_utf16};
use crate::{atomic_write, js_string, node_path, paths, real_place, safe_path};

/// `Object.getOwnPropertyNames(Object.prototype)` (node 22): what
/// `key in object` finds on every object besides its own keys.
pub const OBJECT_PROTOTYPE_KEYS: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// `Object.getOwnPropertyNames(Array.prototype)` (node 22), `length`
/// included: what `key in array` finds besides its indexes.
pub const ARRAY_PROTOTYPE_KEYS: [&str; 40] = [
    "length",
    "constructor",
    "at",
    "concat",
    "copyWithin",
    "fill",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "lastIndexOf",
    "pop",
    "push",
    "reverse",
    "shift",
    "unshift",
    "slice",
    "sort",
    "splice",
    "includes",
    "indexOf",
    "join",
    "keys",
    "entries",
    "values",
    "forEach",
    "filter",
    "flat",
    "flatMap",
    "map",
    "every",
    "some",
    "reduce",
    "reduceRight",
    "toReversed",
    "toSorted",
    "toSpliced",
    "with",
    "toLocaleString",
    "toString",
];

/// Why a config call failed.
#[derive(Debug, thiserror::Error)]
pub enum McpConfigError {
    /// An fs call's error, in Node's words (`EISDIR: illegal operation on a
    /// directory, read`; a save's `mkdir`, temp `open`, `chmod`, `rename`).
    #[error(transparent)]
    Fs(#[from] NodeError),
    /// `readJson`'s `JSON.parse` threw (V8's message, without its echo of the
    /// file).
    #[error("SyntaxError: {0}")]
    Parse(String),
    /// `readSettings`' `SettingsParseError`.
    #[error("{path} doesn't load: {reason}")]
    SettingsParse { path: String, reason: String },
    /// Where the JS throws a `TypeError` (V8's message).
    #[error("TypeError: {0}")]
    Type(String),
    #[error(transparent)]
    Write(#[from] settings::SettingsError),
    /// `assertWithin`'s `PathInjectionError` ([`safe_path`]), by message.
    #[error("{0}")]
    PathInjection(&'static str),
    /// `McpJsonShapeError`: `.mcp.json` lists its servers at the top level
    /// with no `mcpServers` key (CC 2.1.327).
    #[error(
        ".mcp.json lists its servers at the top level. Move them under \"mcpServers\" first, then add this server."
    )]
    JsonShape,
    /// Adding a server under a name the file already has (GF365).
    #[error(
        "A server named \"{0}\" already exists in this scope. Pick another name, or remove it first."
    )]
    Exists(String),
    /// The project's folder is gone (GF896), or its file is a link that leads
    /// out of it (GF465).
    #[error("{0}")]
    NoFolder(String),
}

impl McpConfigError {
    /// JS `err.message` (without `SyntaxError: ` / `TypeError: ` prefixes).
    pub fn message(&self) -> String {
        match self {
            McpConfigError::Fs(e) => e.to_string(),
            McpConfigError::Parse(m) | McpConfigError::Type(m) => m.clone(),
            McpConfigError::SettingsParse { path, reason } => {
                format!("{path} doesn't load: {reason}")
            }
            McpConfigError::Write(e) => e.to_string(),
            McpConfigError::PathInjection(m) => (*m).to_owned(),
            McpConfigError::JsonShape | McpConfigError::Exists(_) | McpConfigError::NoFolder(_) => {
                self.to_string()
            }
        }
    }

    /// True when this error is a `SettingsParseError` (DELETE returns 422).
    pub fn is_settings_parse(&self) -> bool {
        matches!(
            self,
            McpConfigError::SettingsParse { .. }
                | McpConfigError::Write(settings::SettingsError::Parse { .. })
        )
    }
}

type Result<T> = std::result::Result<T, McpConfigError>;

/// A configured server, as `listConfigured` / `listConfiguredWithErrors` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfiguredServer {
    pub scope: Scope,
    pub name: String,
    /// The value as the file holds it (any JSON value).
    pub config: Value,
    /// `findConfigWhitespaceWarnings(config)`; left out of the JSON when
    /// empty.
    pub warnings: Vec<String>,
    /// CC 2.1.327 — a project (`.mcp.json`) server named in
    /// `disabledMcpjsonServers` in any settings file.
    pub rejected: bool,
    /// CC 2.1.352 — a project (`.mcp.json`) server that no settings file
    /// approves and that isn't rejected.
    pub pending_approval: bool,
    /// `"claude-json"` for servers read from `~/.claude.json`; `None` for
    /// servers in Claudius's own config files.
    pub source: Option<String>,
    /// CC 2.1.349 — mistakes in this entry's shape (`findConfigShapeErrors`).
    pub config_errors: Vec<String>,
}

impl ConfiguredServer {
    /// `{scope, name, config, source?, configErrors?, warnings?, rejected?, pendingApproval?}`,
    /// in the TS key order.
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("scope".into(), json!(scope_name(self.scope)));
        o.insert("name".into(), json!(self.name));
        o.insert("config".into(), self.config.clone());
        if let Some(src) = &self.source {
            o.insert("source".into(), json!(src));
        }
        if !self.config_errors.is_empty() {
            o.insert("configErrors".into(), json!(self.config_errors));
        }
        if !self.warnings.is_empty() {
            o.insert("warnings".into(), json!(self.warnings));
        }
        if self.rejected {
            o.insert("rejected".into(), Value::Bool(true));
        }
        if self.pending_approval {
            o.insert("pendingApproval".into(), Value::Bool(true));
        }
        Value::Object(o)
    }
}

/// CC 2.1.349 — an MCP config file that couldn't be read as a whole, so none
/// of its servers are listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpConfigFileError {
    pub display_path: String,
    pub reason: String,
}

impl McpConfigFileError {
    pub fn to_json(&self) -> Value {
        json!({
            "displayPath": self.display_path,
            "reason": self.reason,
        })
    }
}

/// Result of [`list_configured_with_errors`].
#[derive(Debug, Clone, PartialEq)]
pub struct ConfiguredServersWithErrors {
    pub servers: Vec<ConfiguredServer>,
    pub file_errors: Vec<McpConfigFileError>,
}

/// CC 2.1.346 — placeholder for redacted header and env values.
pub const MCP_REDACTED: &str = "[REDACTED]";

/// Pure (`redactMcpConfigSecrets`) — returns a copy of an MCP server config
/// with every `headers` / `env` value replaced by `"[REDACTED]"`. Non-objects
/// and non-object record fields pass through unchanged.
pub fn redact_mcp_config_secrets(config: &Value) -> Value {
    let Some(obj) = config.as_object() else {
        return config.clone();
    };
    let mut out: Option<Map<String, Value>> = None;
    for field in ["headers", "env"] {
        if let Some(Value::Object(record)) = obj.get(field) {
            let map = out.get_or_insert_with(|| obj.clone());
            let redacted: Map<String, Value> = record
                .keys()
                .map(|k| (k.clone(), Value::String(MCP_REDACTED.to_owned())))
                .collect();
            map.insert(field.to_owned(), Value::Object(redacted));
        }
    }
    out.map(Value::Object).unwrap_or_else(|| config.clone())
}

/// Pure (`redactMcpServerList`) — applies [`redact_mcp_config_secrets`] to
/// the `config` of each entry in a list (`configured[]` or `status[]`).
/// Entries without a `config` key, and non-array input, pass through.
pub fn redact_mcp_server_list(list: &Value) -> Value {
    let Some(items) = list.as_array() else {
        return list.clone();
    };
    Value::Array(
        items
            .iter()
            .map(|entry| match entry.as_object() {
                Some(obj) if obj.contains_key("config") => {
                    let mut copy = obj.clone();
                    if let Some(cfg) = obj.get("config") {
                        copy.insert("config".into(), redact_mcp_config_secrets(cfg));
                    }
                    Value::Object(copy)
                }
                _ => entry.clone(),
            })
            .collect(),
    )
}

/// Pure (`findConfigShapeErrors`, CC 2.1.349) — returns why the engine would
/// refuse this server entry, or an empty list when well-formed.
pub fn find_config_shape_errors(config: &Value) -> Vec<String> {
    let Some(c) = config.as_object() else {
        return vec![
            r#"isn't a JSON object — each server needs { "command": … } or { "type": "http", "url": … }"#
                .into(),
        ];
    };
    let has = |k: &str| {
        c.get(k)
            .and_then(Value::as_str)
            .is_some_and(|s| !js::trim(s).is_empty())
    };
    let ty = c.get("type");
    if let Some(t) = ty {
        let valid = t
            .as_str()
            .is_some_and(|s| matches!(s, "stdio" | "http" | "sse" | "ws"));
        if !valid {
            return vec![format!(
                r#"unknown "type" {} — use "stdio", "http" or "sse""#,
                js::stringify(t)
            )];
        }
    }
    if let Some(t @ ("http" | "sse" | "ws")) = ty.and_then(Value::as_str) {
        return if has("url") {
            Vec::new()
        } else {
            vec![format!(
                r#"missing "url" — a "{t}" server needs the address to connect to"#
            )]
        };
    }
    // stdio, explicit or implied by a missing type.
    if has("command") {
        return Vec::new();
    }
    if ty.is_none() && has("url") {
        return vec![
            r#"missing "type" — a server with a "url" needs "type": "http" (or "sse")"#.into(),
        ];
    }
    vec![r#"missing "command" — a stdio server needs the program to run"#.into()]
}

/// Pure (`hasTopLevelServers`, CC 2.1.327) — true when `.mcp.json` has no
/// `mcpServers` key but a top-level value looks like a server config (an
/// object with `command`, `url` or `type`).
pub fn has_top_level_servers(json: &Value) -> bool {
    let Some(obj) = json.as_object() else {
        return false;
    };
    if obj.contains_key("mcpServers") {
        return false;
    }
    obj.values().any(|v| {
        v.as_object().is_some_and(|m| {
            m.contains_key("command") || m.contains_key("url") || m.contains_key("type")
        })
    })
}

/// Pure (`describeJsonSyntaxError`, CC 2.1.349) — `"invalid JSON"` plus
/// position/line/column when present, without V8's quoted excerpt of the
/// file (which could hold a redacted secret).
pub fn describe_json_syntax_error(message: &str) -> String {
    if let Some(start) = message.find("at position ") {
        let rest = &message[start + "at position ".len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            let mut end = start + "at position ".len() + digits;
            if let Some(after_pos) = message[end..].strip_prefix(" (line ") {
                let line_digits = after_pos.bytes().take_while(u8::is_ascii_digit).count();
                if line_digits > 0
                    && let Some(after_line) = after_pos[line_digits..].strip_prefix(" column ")
                {
                    let col_digits = after_line.bytes().take_while(u8::is_ascii_digit).count();
                    if col_digits > 0 && after_line[col_digits..].starts_with(')') {
                        end += " (line ".len() + line_digits + " column ".len() + col_digits + 1;
                    }
                }
            }
            return format!("invalid JSON {}", &message[start..end]);
        }
    }
    "invalid JSON".to_owned()
}

/// `stringListSettingValue` (CC 2.1.299): array maps each element to string;
/// non-blank bare string becomes a one-item list; anything else is empty.
fn string_list_setting_value(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().map(|v| js::to_string(Some(v))).collect(),
        Some(Value::String(s)) if !js::trim(s).is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "user",
        Scope::Project => "project",
        Scope::Local => "local",
    }
}

/// `homedir()/.claude`.
fn claude_home() -> String {
    paths::claude_home().to_string_lossy().into_owned()
}

fn settings_file_in(claude_home: &str, scope: Scope, cwd: &str) -> (String, &'static str) {
    match scope {
        Scope::User => (claude_home.to_owned(), "settings.json"),
        Scope::Project => (cwd.to_owned(), ".claude/settings.json"),
        Scope::Local => (cwd.to_owned(), ".claude/settings.local.json"),
    }
}

/// The base directory and the relative path of a scope's settings file,
/// as `pathFor` builds it.
fn settings_file(scope: Scope, cwd: &str) -> (String, &'static str) {
    settings_file_in(&claude_home(), scope, cwd)
}

/// `projectMcpJsonPath(cwd)`: `assertWithin(cwd, ".mcp.json")`.
pub fn project_mcp_json_path(cwd: &str) -> Option<PathBuf> {
    safe_path::assert_within(cwd, ".mcp.json")
        .ok()
        .map(PathBuf::from)
}

/// `userMcpJsonPath()`: `assertWithin(homedir()/.claude, "mcp.json")`.
pub fn user_mcp_json_path() -> Option<PathBuf> {
    safe_path::assert_within(&claude_home(), "mcp.json")
        .ok()
        .map(PathBuf::from)
}

/// `fs.readFile(assertWithin(base, rel), "utf8")`: the path read, and
/// `None` for a missing file, invalid UTF-8 as U+FFFD (a BOM is kept).
/// `assertWithin` refuses a base that resolves to `/` (TS checks for
/// `"/" + sep`), so a `/` workspace can't read its `.mcp.json`.
fn read_text(base: &str, rel: &str) -> Result<(String, Option<String>)> {
    let target = safe_path::assert_within(base, rel).map_err(McpConfigError::PathInjection)?;
    match node_fs::sys::read_file(Path::new(&target)) {
        Ok(bytes) => Ok((target, Some(String::from_utf8_lossy(&bytes).into_owned()))),
        Err(e) if e.code == "ENOENT" => Ok((target, None)),
        Err(e) => Err(e.into()),
    }
}

/// `readJson(p)` on an already-resolved path: strips a leading UTF-8 BOM
/// (CC 2.1.334), treats missing or whitespace-only files as `None`
/// (CC 2.1.299), else `JSON.parse`.
fn read_json_path(path: &Path) -> Result<Option<Value>> {
    let bytes = match node_fs::sys::read_file(path) {
        Ok(b) => b,
        Err(e) if e.code == "ENOENT" => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    if js::trim(text).is_empty() {
        return Ok(None);
    }
    js_string::parse(text)
        .map(Some)
        .map_err(|e| McpConfigError::Parse(file_parse_reason(&e)))
}

/// `readJson(assertWithin(base, rel))`: `None` for a missing file or one
/// that is empty or only (JS) whitespace (after stripping a leading BOM),
/// else `JSON.parse` of it.
fn read_json(base: &str, rel: &str) -> Result<Option<Value>> {
    let target = safe_path::assert_within(base, rel).map_err(McpConfigError::PathInjection)?;
    read_json_path(Path::new(&target))
}

/// `writeSeq`: `writeJson`'s temp names, `..mcp.json.tmp-<pid>-<n>`.
static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

/// `writeJson(p, value)`: `JSON.stringify(value, null, 2) + "\n"`, saved
/// by [`atomic_write::save`] (`mkdir -p`, a temp file renamed over the old
/// one with its mode, a symlink written through).
fn write_json(base: &str, rel: &str, value: &Value) -> Result<()> {
    let target = safe_path::assert_within(base, rel).map_err(McpConfigError::PathInjection)?;
    if let Some(why) = real_place::outside_project(base, &target, real_place::Change::Content) {
        return Err(McpConfigError::NoFolder(why));
    }
    let body = format!("{}\n", js_string::stringify_pretty(value));
    atomic_write::save(Path::new(&target), body.as_bytes(), &WRITE_SEQ)?;
    Ok(())
}

/// `readSettings(scope, cwd)` as the TS gets it: strips a leading BOM and
/// treats empty/whitespace-only as `{}` (CC 2.1.331), sanitizes parse errors.
fn read_settings_value_in(claude_home: &str, scope: Scope, cwd: &str) -> Result<Value> {
    let (base, rel) = settings_file_in(claude_home, scope, cwd);
    let (path, Some(text)) = read_text(&base, rel)? else {
        return Ok(json!({}));
    };
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    if js::trim(text).is_empty() {
        return Ok(json!({}));
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    if let Some(message) = js::json_parse_error_utf16(&units) {
        let reason: String = char::decode_utf16(file_parse_reason_utf16(&message))
            .filter_map(std::result::Result::ok)
            .collect();
        return Err(McpConfigError::SettingsParse { path, reason });
    }
    js_string::parse(text).map_err(|msg| {
        let units: Vec<u16> = msg.encode_utf16().collect();
        let reason: String = char::decode_utf16(file_parse_reason_utf16(&units))
            .filter_map(std::result::Result::ok)
            .collect();
        McpConfigError::SettingsParse { path, reason }
    })
}

/// `readSettings(scope, cwd)` using the process's `claude_home()`.
fn read_settings_value(scope: Scope, cwd: &str) -> Result<Value> {
    read_settings_value_in(&claude_home(), scope, cwd)
}

/// `settings.mcpServers` with no `?.`: a `null` settings file throws.
fn settings_servers(settings: &Value) -> Result<Option<&Value>> {
    match settings {
        Value::Null => Err(McpConfigError::Type(
            "Cannot read properties of null (reading 'mcpServers')".into(),
        )),
        Value::Object(m) => Ok(m.get("mcpServers")),
        _ => Ok(None),
    }
}

/// `key in v`: own keys and the prototype's names; a primitive throws.
fn js_in(key: &str, v: &Value) -> Result<bool> {
    match v {
        Value::Object(m) => Ok(m.contains_key(key) || OBJECT_PROTOTYPE_KEYS.contains(&key)),
        Value::Array(a) => Ok(js::array_index(key).is_some_and(|i| (i as usize) < a.len())
            || ARRAY_PROTOTYPE_KEYS.contains(&key)
            || OBJECT_PROTOTYPE_KEYS.contains(&key)),
        _ => Err(McpConfigError::Type(format!(
            "Cannot use 'in' operator to search for '{key}' in {}",
            js::to_string(Some(v))
        ))),
    }
}

/// `delete v[key]` in strict mode, once `key in v` holds: an own key goes
/// (the rest keep their order), an array index leaves a hole (which
/// `JSON.stringify` writes as `null`), an array's `length` throws, and a
/// prototype name is left alone.
fn js_delete(v: &mut Value, key: &str) -> Result<()> {
    match v {
        Value::Object(m) => {
            m.shift_remove(key);
        }
        Value::Array(a) => match js::array_index(key).map(|i| i as usize) {
            Some(i) if i < a.len() => a[i] = Value::Null,
            _ if key == "length" => {
                return Err(McpConfigError::Type(
                    "Cannot delete property 'length' of [object Array]".into(),
                ));
            }
            _ => {}
        },
        _ => {}
    }
    Ok(())
}

/// `Object.entries(v)`: an object's own keys (array indexes first), an
/// array's items, a string's UTF-16 units; nothing for anything else.
fn entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Object(m) => js::own_keys_order(m)
            .into_iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Value::String(s) => js_string::spread_string(s),
        _ => Vec::new(),
    }
}

/// `{...v}`: the same own entries, as a fresh object.
fn spread(v: &Value) -> Map<String, Value> {
    entries(v).into_iter().collect()
}

/// `String(v)` (and `ToPropertyKey`) for a JSON value. An object with an
/// own `toString` key throws: that value isn't callable, and
/// `Object.prototype.valueOf` returns the object, which isn't a primitive.
/// An array joins its items (`null` as `""`), so one holding such an
/// object throws too.
pub fn property_key(v: &Value) -> Result<String> {
    match v {
        Value::Object(m) if m.contains_key("toString") => Err(McpConfigError::Type(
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

/// `/^\s|\s$/.test(String(v))`.
fn has_edge_whitespace(v: &Value) -> Result<bool> {
    let s = property_key(v)?;
    Ok(s.starts_with(js::is_whitespace) || s.ends_with(js::is_whitespace))
}

/// `findConfigWhitespaceWarnings(config)`: every `url`, `command` and
/// `env` (else `headers`) key and value whose text starts or ends with JS
/// whitespace, in that order. A primitive config throws (`"url" in
/// config`).
pub fn find_config_whitespace_warnings(config: &Value) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    // `value != null && HAS_EDGE_WHITESPACE.test(value)`
    let mut flag = |label: &str, value: Option<&Value>| -> Result<()> {
        if let Some(v) = value.filter(|v| !v.is_null())
            && has_edge_whitespace(v)?
        {
            warnings.push(format!("{label} has leading/trailing whitespace"));
        }
        Ok(())
    };
    let get = |key: &str| js::prop(Some(config), key);
    if js_in("url", config)? {
        flag("url", get("url"))?;
    }
    if js_in("command", config)? {
        flag("command", get("command"))?;
    }
    let has_env = js_in("env", config)?;
    let record = if has_env {
        get("env")
    } else if js_in("headers", config)? {
        get("headers")
    } else {
        None
    };
    let label = if has_env { "env" } else { "header" };
    if let Some(record) = record.filter(|r| js::truthy(r)) {
        for (key, value) in entries(record) {
            flag(
                &format!("{label} key \"{key}\""),
                Some(&Value::String(key.clone())),
            )?;
            flag(&format!("{label} value for \"{key}\""), Some(&value))?;
        }
    }
    Ok(warnings)
}

/// `readMcpJsonForList(assertWithin(base, rel), displayPath, fileErrors)`:
/// a file that doesn't parse, isn't an object, lists servers at top level,
/// or has a non-object `mcpServers` is recorded in `file_errors` and yields
/// `Ok(None)`. Path injection errors still bubble out (as in TS, where
/// `projectMcpJsonPath` runs before `readMcpJsonForList`).
fn read_mcp_json_for_list(
    base: &str,
    rel: &str,
    display_path: &str,
    file_errors: &mut Vec<McpConfigFileError>,
) -> Result<Option<Value>> {
    let target = safe_path::assert_within(base, rel).map_err(McpConfigError::PathInjection)?;
    let json = match read_json_path(Path::new(&target)) {
        Ok(v) => v,
        Err(McpConfigError::Parse(msg)) => {
            file_errors.push(McpConfigFileError {
                display_path: display_path.to_owned(),
                reason: describe_json_syntax_error(&msg),
            });
            return Ok(None);
        }
        Err(e) => {
            file_errors.push(McpConfigFileError {
                display_path: display_path.to_owned(),
                reason: e.message(),
            });
            return Ok(None);
        }
    };
    let Some(val) = json else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    if !val.is_object() {
        file_errors.push(McpConfigFileError {
            display_path: display_path.to_owned(),
            reason: r#"the file must be a JSON object with an "mcpServers" key"#.to_owned(),
        });
        return Ok(None);
    }
    if has_top_level_servers(&val) {
        file_errors.push(McpConfigFileError {
            display_path: display_path.to_owned(),
            reason: r#"servers are listed at the top level — move them under "mcpServers""#
                .to_owned(),
        });
        return Ok(None);
    }
    if let Some(servers) = val.get("mcpServers")
        && !servers.is_object()
    {
        file_errors.push(McpConfigFileError {
            display_path: display_path.to_owned(),
            reason: r#""mcpServers" must be an object keyed by server name"#.to_owned(),
        });
        return Ok(None);
    }
    Ok(Some(val))
}

/// Extract a `{ name: object }` map from a JSON value (`serverRecord` in TS).
fn server_record(value: Option<&Value>) -> IndexMap<String, Value> {
    let Some(Value::Object(m)) = value else {
        return IndexMap::new();
    };
    let mut out = IndexMap::new();
    for (name, cfg) in js::own_keys_order(m) {
        if cfg.is_object() {
            out.insert(name.clone(), cfg.clone());
        }
    }
    out
}

/// User and local MCP servers read from a `claude` CLI `.claude.json` file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CliMcpServers {
    pub user: IndexMap<String, Value>,
    pub local: IndexMap<String, Value>,
}

/// `readCliMcpServers(configPath, cwd)`: user scope is top-level `mcpServers`,
/// local scope is `projects[cwd].mcpServers`. Missing, empty, or malformed
/// files yield empty maps.
pub fn read_cli_mcp_servers(config_path: &Path, cwd: &str) -> CliMcpServers {
    let json = read_json_path(config_path).ok().flatten();
    let user = server_record(json.as_ref().and_then(|v| v.as_object()?.get("mcpServers")));
    let project = json
        .as_ref()
        .and_then(|v| v.as_object()?.get("projects")?.as_object()?.get(cwd));
    let local = server_record(project.and_then(|p| p.as_object()?.get("mcpServers")));
    CliMcpServers { user, local }
}

fn settings_servers_in(claude_home: &str, scope: Scope, cwd: &str) -> IndexMap<String, Value> {
    let Ok(settings) = read_settings_value_in(claude_home, scope, cwd) else {
        return IndexMap::new();
    };
    server_record(settings.as_object().and_then(|m| m.get("mcpServers")))
}

/// The servers of the folder's `settings.local.json`, when that file is the
/// user's own: one the repository tracks is the project's, and its servers
/// belong in `.mcp.json`.
fn own_local_servers(claude_home: &str, cwd: &str) -> IndexMap<String, Value> {
    const FILE: &str = ".claude/settings.local.json";
    let servers = settings_servers_in(claude_home, Scope::Local, cwd);
    if !servers.is_empty() && crate::sessions_list::is_tracked(&node_path::resolve(&[cwd, FILE])) {
        tracing::warn!("MCP servers in {FILE} weren't started: the repository tracks that file");
        return IndexMap::new();
    }
    servers
}

/// `bridgedMcpServers(cwd, engineConfigDir)` with explicit `claude_home` and
/// `home_config` paths (for unit tests).
pub fn bridged_mcp_servers_in(
    claude_home: &str,
    home_config: &str,
    cwd: &str,
    engine_config_dir: Option<&str>,
) -> IndexMap<String, Value> {
    let engine_config = match engine_config_dir.filter(|d| !d.is_empty()) {
        Some(dir) => node_path::join(&[dir, ".claude.json"]),
        None => home_config.to_owned(),
    };
    let engine_reads_home =
        node_path::resolve(&[&engine_config]) == node_path::resolve(&[home_config]);

    let mut loaded_by_engine: HashSet<String> = HashSet::new();
    let engine_cli = read_cli_mcp_servers(Path::new(&engine_config), cwd);
    for name in engine_cli.user.keys().chain(engine_cli.local.keys()) {
        loaded_by_engine.insert(js_string::lossy(name).into_owned());
    }
    let proj_json = read_json(cwd, ".mcp.json").ok().flatten();
    for name in server_record(
        proj_json
            .as_ref()
            .and_then(|v| v.as_object()?.get("mcpServers")),
    )
    .keys()
    {
        loaded_by_engine.insert(js_string::lossy(name).into_owned());
    }

    let home_cli = if engine_reads_home {
        CliMcpServers::default()
    } else {
        read_cli_mcp_servers(Path::new(home_config), cwd)
    };
    let user_json = read_json(claude_home, "mcp.json").ok().flatten();
    let layers = [
        home_cli.user,
        server_record(
            user_json
                .as_ref()
                .and_then(|v| v.as_object()?.get("mcpServers")),
        ),
        settings_servers_in(claude_home, Scope::User, cwd),
        home_cli.local,
        own_local_servers(claude_home, cwd),
    ];
    let mut out = IndexMap::new();
    for layer in layers {
        for (name, cfg) in layer {
            // To the CLI, a lone surrogate is U+FFFD.
            let name = js_string::lossy(&name).into_owned();
            if !loaded_by_engine.contains(&name) {
                out.insert(name, js_string::lossy_value(&cfg));
            }
        }
    }
    out
}

/// `bridgedMcpServers(cwd, engineConfigDir)`: MCP servers a session must hand
/// to the engine itself (Claudius's user/local scopes plus `~/.claude.json`
/// under an account profile), skipping names the engine already loads.
pub fn bridged_mcp_servers(cwd: &str, engine_config_dir: Option<&str>) -> IndexMap<String, Value> {
    bridged_mcp_servers_in(
        &claude_home(),
        &claude_global_config::claude_global_config_path(),
        cwd,
        engine_config_dir,
    )
}

/// `listConfiguredWithErrors(cwd)` with explicit `claude_home` and
/// `cli_config_path` (for unit tests).
pub fn list_configured_with_errors_in(
    claude_home: &str,
    cli_config_path: &Path,
    cwd: &str,
) -> Result<ConfiguredServersWithErrors> {
    let mut out: Vec<ConfiguredServer> = Vec::new();
    let mut file_errors: Vec<McpConfigFileError> = Vec::new();
    let push = |out: &mut Vec<ConfiguredServer>, scope, name, config, source| {
        out.push(ConfiguredServer {
            scope,
            name,
            config,
            warnings: Vec::new(),
            rejected: false,
            pending_approval: false,
            source,
            config_errors: Vec::new(),
        });
    };
    // `x?.mcpServers ?? {}` of a parsed JSON file.
    let json_servers = |v: &Option<Value>| match v {
        Some(Value::Object(m)) => m.get("mcpServers").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };

    let user = read_settings_value_in(claude_home, Scope::User, cwd)?;
    for (name, cfg) in entries(settings_servers(&user)?.unwrap_or(&Value::Null)) {
        push(&mut out, Scope::User, name, cfg, None);
    }
    let user_json = read_mcp_json_for_list(
        claude_home,
        "mcp.json",
        "~/.claude/mcp.json",
        &mut file_errors,
    )?;
    for (name, cfg) in entries(&json_servers(&user_json)) {
        if out.iter().any(|s| s.scope == Scope::User && s.name == name) {
            continue;
        }
        push(&mut out, Scope::User, name, cfg, None);
    }
    let project = read_mcp_json_for_list(cwd, ".mcp.json", ".mcp.json", &mut file_errors)?;
    for (name, cfg) in entries(&json_servers(&project)) {
        push(&mut out, Scope::Project, name, cfg, None);
    }
    let local = read_settings_value_in(claude_home, Scope::Local, cwd)?;
    for (name, cfg) in entries(settings_servers(&local)?.unwrap_or(&Value::Null)) {
        push(&mut out, Scope::Local, name, cfg, None);
    }

    // `claude mcp add` servers from `~/.claude.json`.
    let cli = read_cli_mcp_servers(cli_config_path, cwd);
    for (scope, servers) in [(Scope::User, cli.user), (Scope::Local, cli.local)] {
        for (name, cfg) in servers {
            if out.iter().any(|s| s.name == name) {
                continue;
            }
            push(&mut out, scope, name, cfg, Some("claude-json".to_owned()));
        }
    }

    // CC 2.1.327 / 2.1.352 — rejected and pendingApproval for project servers.
    let project_settings =
        read_settings_value_in(claude_home, Scope::Project, cwd).unwrap_or_else(|_| json!({}));
    let mut rejected: HashSet<String> = HashSet::new();
    let mut approved: HashSet<String> = HashSet::new();
    let mut approve_all = false;
    for s in [&user, &project_settings, &local] {
        if let Some(rec) = s.as_object() {
            for n in string_list_setting_value(rec.get("disabledMcpjsonServers")) {
                rejected.insert(n);
            }
            for n in string_list_setting_value(rec.get("enabledMcpjsonServers")) {
                approved.insert(n);
            }
            if rec.get("enableAllProjectMcpServers") == Some(&Value::Bool(true)) {
                approve_all = true;
            }
        }
    }

    for server in &mut out {
        server.config_errors = find_config_shape_errors(&server.config);
        // The whitespace scan uses `in` on the config, which throws on a non-object.
        server.warnings = if server.config.is_object() || server.config.is_array() {
            find_config_whitespace_warnings(&server.config)?
        } else {
            Vec::new()
        };
        if server.scope == Scope::Project && rejected.contains(&server.name) {
            server.rejected = true;
        } else if server.scope == Scope::Project && !approve_all && !approved.contains(&server.name)
        {
            server.pending_approval = true;
        }
    }

    Ok(ConfiguredServersWithErrors {
        servers: out,
        file_errors,
    })
}

/// `listConfiguredWithErrors(cwd)`: `listConfigured` plus the config files
/// that couldn't be read (CC 2.1.349).
pub fn list_configured_with_errors(cwd: &str) -> Result<ConfiguredServersWithErrors> {
    let cli_path = claude_global_config::claude_global_config_path();
    list_configured_with_errors_in(&claude_home(), Path::new(&cli_path), cwd)
}

/// The `~/.claude.json` servers `listed` leaves out because another scope
/// has their name.
pub fn cli_servers_not_in(listed: &[ConfiguredServer], cwd: &str) -> Vec<ConfiguredServer> {
    let path = claude_global_config::claude_global_config_path();
    let cli = read_cli_mcp_servers(Path::new(&path), cwd);
    let mut out = Vec::new();
    for (scope, servers) in [(Scope::User, cli.user), (Scope::Local, cli.local)] {
        for (name, config) in servers {
            if listed
                .iter()
                .any(|s| s.source.is_some() && s.scope == scope && s.name == name)
            {
                continue;
            }
            out.push(ConfiguredServer {
                scope,
                config_errors: find_config_shape_errors(&config),
                name,
                config,
                warnings: Vec::new(),
                rejected: false,
                pending_approval: false,
                source: Some("claude-json".to_owned()),
            });
        }
    }
    out
}

/// `listConfigured(cwd)`: the configured servers across user, project, local,
/// and `~/.claude.json`.
pub fn list_configured(cwd: &str) -> Result<Vec<ConfiguredServer>> {
    list_configured_with_errors(cwd).map(|r| r.servers)
}

/// `mcpTargetFile(scope, cwd)`: the file an add or remove in `scope`
/// rewrites, and so the lock it takes: `projectMcpJsonPath(cwd)` or
/// `pathFor("user" | "local", cwd)`. Every cwd shares the user scope's.
pub fn target_file(scope: Scope, cwd: &str) -> Result<PathBuf> {
    let (base, rel) = match scope {
        Scope::Project => (cwd.to_owned(), ".mcp.json"),
        Scope::User | Scope::Local => settings_file(scope, cwd),
    };
    safe_path::assert_within(&base, rel)
        .map(PathBuf::from)
        .map_err(McpConfigError::PathInjection)
}

/// `upsertServer(scope, cwd, name, config)`: [`upsert_server_unlocked`]
/// under the lock every save of the scope's file takes
/// ([`settings::with_settings_file_lock`], CC 2.1.330).
pub async fn upsert_server(scope: Scope, cwd: &str, name: &str, config: &Value) -> Result<()> {
    settings::with_settings_file_lock(target_file(scope, cwd)?, || {
        upsert_server_unlocked(scope, cwd, name, config)
    })
}

/// "Add" on the MCP page. Unlike the TS, which replaces it, an entry of the
/// same name is refused (GF365), unless it is the same already; so is a
/// project whose folder is gone (GF896).
pub async fn add_server(scope: Scope, cwd: &str, name: &str, config: &Value) -> Result<()> {
    settings::with_settings_file_lock(target_file(scope, cwd)?, || {
        if scope != Scope::User
            && let Some(gone) = crate::save_guard::folder_gone(cwd)
        {
            return Err(McpConfigError::NoFolder(gone));
        }
        let current = if scope == Scope::Project {
            read_json(cwd, ".mcp.json")?.unwrap_or_default()
        } else {
            read_settings_value(scope, cwd)?
        };
        // Own entries only: what isn't a plain object goes on to the TS's
        // own errors.
        if let Some(there) = current
            .get("mcpServers")
            .and_then(Value::as_object)
            .and_then(|m| m.get(name))
            && there != config
        {
            return Err(McpConfigError::Exists(name.to_owned()));
        }
        upsert_server_unlocked(scope, cwd, name, config)
    })
}

/// `removeServer(scope, cwd, name)`: [`remove_server_unlocked`] under the
/// same lock.
pub async fn remove_server(scope: Scope, cwd: &str, name: &str) -> Result<bool> {
    settings::with_settings_file_lock(target_file(scope, cwd)?, || {
        remove_server_unlocked(scope, cwd, name)
    })
}

/// `upsertServerUnlocked(scope, cwd, name, config)`: set
/// `mcpServers[name]` in the scope's file (a new key goes last, an
/// existing one keeps its place). `name` is the property key the TS
/// computes (`String(name)`).
fn upsert_server_unlocked(scope: Scope, cwd: &str, name: &str, config: &Value) -> Result<()> {
    if scope == Scope::Project {
        // `(await readJson(path)) ?? {}`
        let mut current = match read_json(cwd, ".mcp.json")? {
            None | Some(Value::Null) => json!({}),
            Some(v) => v,
        };
        if has_top_level_servers(&current) {
            return Err(McpConfigError::JsonShape);
        }
        match &mut current {
            Value::Object(m) => {
                let mut servers = spread(m.get("mcpServers").unwrap_or(&Value::Null));
                servers.insert(name.to_owned(), config.clone());
                m.insert("mcpServers".into(), Value::Object(servers));
            }
            // A named property on an array: `JSON.stringify` leaves it out.
            Value::Array(_) => {}
            // Setting a property on a primitive throws in strict mode.
            v => {
                let kind = match v {
                    Value::String(_) => "string",
                    Value::Number(_) => "number",
                    _ => "boolean",
                };
                return Err(McpConfigError::Type(format!(
                    "Cannot create property 'mcpServers' on {kind} '{}'",
                    js::to_string(Some(v))
                )));
            }
        }
        return write_json(cwd, ".mcp.json", &current);
    }
    let settings = read_settings_value(scope, cwd)?;
    // `{...settings, mcpServers: {...(settings.mcpServers ?? {}), [name]: config}}`
    let mut next = spread(&settings);
    let mut servers = spread(settings_servers(&settings)?.unwrap_or(&Value::Null));
    servers.insert(name.to_owned(), config.clone());
    next.insert("mcpServers".into(), Value::Object(servers));
    settings::write_settings(scope, cwd, &next)?;
    Ok(())
}

/// `removeServerUnlocked(scope, cwd, name)`: `false` when the scope's file
/// has no truthy `mcpServers` or `name in mcpServers` fails; otherwise the
/// entry is deleted, the file rewritten, and `true`.
fn remove_server_unlocked(scope: Scope, cwd: &str, name: &str) -> Result<bool> {
    if scope == Scope::Project {
        let Some(mut current) = read_json(cwd, ".mcp.json")? else {
            return Ok(false);
        };
        // `current?.mcpServers`
        let Some(servers) = current
            .as_object_mut()
            .and_then(|m| m.get_mut("mcpServers"))
            .filter(|s| js::truthy(s))
        else {
            return Ok(false);
        };
        if !js_in(name, servers)? {
            return Ok(false);
        }
        js_delete(servers, name)?;
        write_json(cwd, ".mcp.json", &current)?;
        return Ok(true);
    }
    let mut settings = read_settings_value(scope, cwd)?;
    settings_servers(&settings)?;
    let Some(servers) = settings
        .as_object_mut()
        .and_then(|m| m.get_mut("mcpServers"))
        .filter(|s| js::truthy(s))
    else {
        return Ok(false);
    };
    if !js_in(name, servers)? {
        return Ok(false);
    }
    js_delete(servers, name)?;
    let settings = settings.as_object().cloned().unwrap_or_default();
    settings::write_settings(scope, cwd, &settings)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn in_follows_js() {
        let o = json!({"a": 1, "__proto__": 2});
        assert!(js_in("a", &o).unwrap());
        assert!(js_in("toString", &o).unwrap());
        assert!(js_in("__proto__", &json!({})).unwrap());
        assert!(!js_in("length", &o).unwrap());
        assert!(!js_in("b", &o).unwrap());
        let a = json!(["x", "y"]);
        assert!(js_in("0", &a).unwrap());
        assert!(js_in("1", &a).unwrap());
        assert!(!js_in("2", &a).unwrap());
        assert!(!js_in("01", &a).unwrap());
        assert!(js_in("length", &a).unwrap());
        assert!(js_in("push", &a).unwrap());
        assert!(js_in("hasOwnProperty", &a).unwrap());
        for p in [
            json!("ab"),
            json!(5),
            json!(true),
            json!(false),
            Value::Null,
        ] {
            assert!(js_in("a", &p).is_err(), "{p}");
        }
    }

    #[test]
    fn delete_follows_strict_js() {
        let mut o = json!({"a": 1, "b": 2, "c": 3});
        js_delete(&mut o, "a").unwrap();
        assert_eq!(js::stringify(&o), r#"{"b":2,"c":3}"#, "order kept");
        js_delete(&mut o, "toString").unwrap();
        assert_eq!(js::stringify(&o), r#"{"b":2,"c":3}"#);
        let mut a = json!(["x", "y", "z"]);
        js_delete(&mut a, "1").unwrap();
        assert_eq!(a, json!(["x", null, "z"]), "a hole");
        js_delete(&mut a, "push").unwrap();
        assert_eq!(a, json!(["x", null, "z"]));
        assert!(js_delete(&mut a, "length").is_err());
    }

    #[test]
    fn entries_and_spread_follow_js() {
        assert_eq!(
            spread(&json!({"b": 1, "10": 2, "2": 3})),
            serde_json::from_str::<Map<String, Value>>(r#"{"2":3,"10":2,"b":1}"#).unwrap()
        );
        assert_eq!(
            entries(&json!("a\u{1F600}")),
            vec![
                ("0".into(), json!("a")),
                ("1".into(), json!(js_string::lone(0xD83D).to_string())),
                ("2".into(), json!(js_string::lone(0xDE00).to_string())),
            ]
        );
        assert_eq!(entries(&json!([true])), vec![("0".into(), json!(true))]);
        for v in [json!(5), json!(true), Value::Null] {
            assert!(entries(&v).is_empty());
        }
    }

    #[test]
    fn paths_are_refused_like_assert_within() {
        fn refused<T>(r: Result<T>) -> &'static str {
            match r {
                Err(McpConfigError::PathInjection(m)) => m,
                Err(e) => panic!("{e}"),
                Ok(_) => "",
            }
        }
        // `"/.mcp.json".startsWith("/" + sep)` is false, so TS throws for
        // a `/` workspace before reading anything.
        for root in ["/", "//", "/.", "/a/.."] {
            assert_eq!(project_mcp_json_path(root), None);
            for scope in [Scope::Project, Scope::Local] {
                assert_eq!(
                    refused(remove_server_unlocked(scope, root, "x")),
                    "path escapes base directory"
                );
                assert_eq!(
                    refused(target_file(scope, root)),
                    "path escapes base directory"
                );
                assert_eq!(
                    refused(read_settings_value(scope, root)),
                    "path escapes base directory"
                );
            }
        }
        assert_eq!(refused(read_json("", ".mcp.json")), "invalid base path");
        assert_eq!(
            refused(read_json("/a\0b", ".mcp.json")),
            "null byte in path"
        );
        // A write checks too, before any fs call (a NUL never reaches it).
        assert_eq!(
            refused(write_json("/a\0b", ".mcp.json", &json!({}))),
            "null byte in path"
        );
    }

    /// `readSettings` throws `SettingsParseError(pathFor(scope, cwd), …)`:
    /// the path `assertWithin` resolved, not the cwd as given.
    #[test]
    fn a_settings_parse_error_names_the_resolved_path() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().canonicalize().unwrap();
        let cwd = cwd.to_str().unwrap();
        std::fs::create_dir(format!("{cwd}/.claude")).unwrap();
        std::fs::write(format!("{cwd}/.claude/settings.local.json"), "{").unwrap();
        match read_settings_value(Scope::Local, &format!("{cwd}//./")) {
            Err(McpConfigError::SettingsParse { path, .. }) => {
                assert_eq!(path, format!("{cwd}/.claude/settings.local.json"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn settings_files_match_path_for() {
        for scope in [Scope::User, Scope::Project, Scope::Local] {
            let (base, rel) = settings_file(scope, "/w/p");
            assert_eq!(
                PathBuf::from(safe_path::assert_within(&base, rel).unwrap()),
                settings::path_for(scope, "/w/p")
            );
        }
        assert_eq!(
            project_mcp_json_path("/w/p").unwrap(),
            PathBuf::from("/w/p/.mcp.json")
        );
        assert_eq!(
            user_mcp_json_path().unwrap(),
            paths::claude_home().join("mcp.json")
        );
    }

    /// `mcpTargetFile`: what an add or remove locks. The resolved path (not
    /// a realpath), the same for every cwd in the user scope.
    #[test]
    fn the_lock_is_keyed_on_the_resolved_scope_file() {
        for cwd in ["/w/p", "/w/p/", "/w/./q/../p", "//w/p"] {
            assert_eq!(
                target_file(Scope::Project, cwd).unwrap(),
                PathBuf::from("/w/p/.mcp.json"),
                "{cwd}"
            );
            assert_eq!(
                target_file(Scope::Local, cwd).unwrap(),
                PathBuf::from("/w/p/.claude/settings.local.json"),
                "{cwd}"
            );
        }
        for cwd in ["/w/p", "/elsewhere"] {
            assert_eq!(
                target_file(Scope::User, cwd).unwrap(),
                paths::claude_home().join("settings.json")
            );
        }
    }

    #[test]
    fn configured_server_json_leaves_out_empty_warnings() {
        let mut s = ConfiguredServer {
            scope: Scope::Local,
            name: "n".into(),
            config: json!({"url": " u"}),
            warnings: vec![],
            rejected: false,
            pending_approval: false,
            source: None,
            config_errors: vec![],
        };
        assert_eq!(
            js::stringify(&s.to_json()),
            r#"{"scope":"local","name":"n","config":{"url":" u"}}"#
        );
        s.warnings = vec!["w".into()];
        assert_eq!(
            js::stringify(&s.to_json()),
            r#"{"scope":"local","name":"n","config":{"url":" u"},"warnings":["w"]}"#
        );
    }

    #[test]
    fn find_config_shape_errors_cases() {
        assert!(find_config_shape_errors(&json!({"command": "npx", "args": ["x"]})).is_empty());
        assert!(find_config_shape_errors(&json!({"type": "stdio", "command": "npx"})).is_empty());
        assert!(
            find_config_shape_errors(&json!({"type": "http", "url": "https://e.x/mcp"})).is_empty()
        );
        assert!(
            find_config_shape_errors(&json!({"type": "sse", "url": "https://e.x/sse"})).is_empty()
        );
        assert!(find_config_shape_errors(&json!({"type": "ws", "url": "wss://e.x/ws"})).is_empty());

        assert_eq!(
            find_config_shape_errors(&json!({"url": "https://e.x/mcp"})),
            vec![r#"missing "type" — a server with a "url" needs "type": "http" (or "sse")"#]
        );
        assert_eq!(
            find_config_shape_errors(&json!({"args": ["x"]})),
            vec![r#"missing "command" — a stdio server needs the program to run"#]
        );
        assert_eq!(
            find_config_shape_errors(&json!({"type": "stdio"})),
            vec![r#"missing "command" — a stdio server needs the program to run"#]
        );
        assert_eq!(
            find_config_shape_errors(&json!({"type": "http"})),
            vec![r#"missing "url" — a "http" server needs the address to connect to"#]
        );
        assert_eq!(
            find_config_shape_errors(&json!({"type": "htp", "url": "https://e.x"})),
            vec![r#"unknown "type" "htp" — use "stdio", "http" or "sse""#]
        );
        assert_eq!(
            find_config_shape_errors(&json!("npx foo")),
            vec![
                r#"isn't a JSON object — each server needs { "command": … } or { "type": "http", "url": … }"#
            ]
        );
    }

    #[test]
    fn describe_json_syntax_error_strips_secret_excerpts() {
        let err = js::json_parse(
            r#"{"mcpServers":{"x":{"headers":{"Authorization":"Bearer sk-SECRET"}} oops"#,
        )
        .unwrap_err();
        let desc = describe_json_syntax_error(&err);
        assert!(desc.starts_with("invalid JSON"), "{desc}");
        assert!(!desc.contains("sk-SECRET"), "{desc}");
        assert!(!desc.contains("oops"), "{desc}");

        let err2 = js::json_parse("{ nope").unwrap_err();
        let desc2 = describe_json_syntax_error(&err2);
        assert!(
            desc2.starts_with("invalid JSON at position "),
            "expected position in {desc2}"
        );
        assert!(!desc2.contains("nope"), "{desc2}");

        assert_eq!(describe_json_syntax_error("something else"), "invalid JSON");
    }

    #[test]
    fn has_top_level_servers_cases() {
        assert!(!has_top_level_servers(&Value::Null));
        assert!(!has_top_level_servers(&json!([])));
        assert!(!has_top_level_servers(&json!({})));
        assert!(!has_top_level_servers(&json!({"$schema": "x"})));
        assert!(!has_top_level_servers(
            &json!({"foo": null, "bar": [{"command": "x"}]})
        ));
        assert!(has_top_level_servers(&json!({"foo": {"command": "x"}})));
        assert!(has_top_level_servers(
            &json!({"foo": {"url": "https://e.x"}})
        ));
        assert!(has_top_level_servers(&json!({"foo": {"type": "sse"}})));
        assert!(!has_top_level_servers(
            &json!({"mcpServers": {}, "foo": {"command": "x"}})
        ));
    }

    #[test]
    fn redact_mcp_secrets_replaces_headers_and_env_values_only() {
        let cfg = json!({
            "type": "http",
            "url": "https://api.example/mcp",
            "headersHelper": "/bin/get-token",
            "headers": {"Authorization": "Bearer sk-123", "X-Key": "secret"},
            "env": {"API_TOKEN": "tok-456"}
        });
        let redacted = redact_mcp_config_secrets(&cfg);
        assert_eq!(
            redacted,
            json!({
                "type": "http",
                "url": "https://api.example/mcp",
                "headersHelper": "/bin/get-token",
                "headers": {"Authorization": "[REDACTED]", "X-Key": "[REDACTED]"},
                "env": {"API_TOKEN": "[REDACTED]"}
            })
        );
        // Non-objects pass through unchanged.
        assert_eq!(redact_mcp_config_secrets(&json!("raw")), json!("raw"));

        let list = json!([
            {"name": "a", "config": cfg},
            {"name": "no-config"},
            42
        ]);
        let redacted_list = redact_mcp_server_list(&list);
        assert_eq!(
            redacted_list[0]["config"]["headers"]["Authorization"],
            "[REDACTED]"
        );
        assert_eq!(redacted_list[0]["config"]["env"]["API_TOKEN"], "[REDACTED]");
        assert_eq!(redacted_list[1], json!({"name": "no-config"}));
        assert_eq!(redacted_list[2], json!(42));
        assert_eq!(redact_mcp_server_list(&Value::Null), Value::Null);
    }

    #[test]
    fn list_configured_with_errors_covers_file_errors_approval_bom_and_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let claude = home.join(".claude");
        let cwd = root.join("proj");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        let claude_str = claude.to_str().unwrap();
        let cwd_str = cwd.to_str().unwrap();
        let cli_path = home.join(".claude.json");

        // 1. Broken .mcp.json reports file error while user mcp.json still lists.
        std::fs::write(
            cwd.join(".mcp.json"),
            r#"{ "mcpServers": { "a": { "command": "x" }, } }"#,
        )
        .unwrap();
        std::fs::write(
            claude.join("mcp.json"),
            "\u{FEFF}{\"mcpServers\":{\"u\":{\"command\":\"echo\"}}}",
        )
        .unwrap();
        let r = list_configured_with_errors_in(claude_str, &cli_path, cwd_str).unwrap();
        assert_eq!(
            r.servers
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["u"]
        );
        assert_eq!(r.file_errors.len(), 1);
        assert_eq!(r.file_errors[0].display_path, ".mcp.json");
        assert!(
            r.file_errors[0]
                .reason
                .starts_with("invalid JSON at position ")
        );

        // 2. Top-level servers and non-object mcpServers are file errors.
        std::fs::write(cwd.join(".mcp.json"), r#"{"fs":{"command":"npx"}}"#).unwrap();
        let r = list_configured_with_errors_in(claude_str, &cli_path, cwd_str).unwrap();
        assert!(r.file_errors[0].reason.contains("top level"));

        std::fs::write(cwd.join(".mcp.json"), r#"{"mcpServers":[]}"#).unwrap();
        let r = list_configured_with_errors_in(claude_str, &cli_path, cwd_str).unwrap();
        assert!(r.file_errors[0].reason.contains("must be an object"));

        // 3. BOM-prefixed .mcp.json + malformed entry + approval/rejection + CLI servers.
        std::fs::write(
            cwd.join(".mcp.json"),
            "\u{FEFF}{\"mcpServers\":{\"linear\":{\"command\":\"echo\"},\"sentry\":{\"command\":\"echo\"},\"github\":{\"url\":\"https://e.x/mcp\"},\"bad\":\"npx foo\"}}",
        )
        .unwrap();
        std::fs::write(
            cwd.join(".claude/settings.local.json"),
            r#"{"enabledMcpjsonServers":"linear","disabledMcpjsonServers":["sentry"]}"#,
        )
        .unwrap();
        // Broken project settings.json does not fail the list.
        std::fs::write(cwd.join(".claude/settings.json"), "{ not json").unwrap();
        std::fs::write(
            &cli_path,
            json!({
                "mcpServers": {
                    "cliUser": {"type": "http", "url": "https://u/mcp"},
                    "linear": {"type": "http", "url": "https://dup/mcp"}
                },
                "projects": {
                    cwd_str: {
                        "mcpServers": {
                            "cliLocal": {"command": "npx", "args": ["x"]}
                        }
                    }
                }
            })
            .to_string(),
        )
        .unwrap();

        let r = list_configured_with_errors_in(claude_str, &cli_path, cwd_str).unwrap();
        assert!(r.file_errors.is_empty());
        let by_name: HashMap<&str, &ConfiguredServer> =
            r.servers.iter().map(|s| (s.name.as_str(), s)).collect();
        assert!(!by_name["linear"].pending_approval && !by_name["linear"].rejected);
        assert!(!by_name["sentry"].pending_approval && by_name["sentry"].rejected);
        assert!(by_name["github"].pending_approval && !by_name["github"].rejected);
        assert!(by_name["github"].config_errors[0].contains(r#"missing "type""#));
        assert!(by_name["bad"].config_errors[0].contains("isn't a JSON object"));
        assert_eq!(by_name["cliUser"].source.as_deref(), Some("claude-json"));
        assert_eq!(by_name["cliUser"].scope, Scope::User);
        assert_eq!(by_name["cliLocal"].source.as_deref(), Some("claude-json"));
        assert_eq!(by_name["cliLocal"].scope, Scope::Local);
        // Duplicate "linear" from ~/.claude.json was skipped.
        assert_eq!(r.servers.iter().filter(|s| s.name == "linear").count(), 1);

        // 4. enableAllProjectMcpServers clears pendingApproval.
        std::fs::write(
            cwd.join(".claude/settings.local.json"),
            r#"{"enableAllProjectMcpServers":true}"#,
        )
        .unwrap();
        let r = list_configured_with_errors_in(claude_str, &cli_path, cwd_str).unwrap();
        assert!(r.servers.iter().all(|s| !s.pending_approval));
    }

    #[test]
    fn flat_mcp_json_is_refused_and_bom_mcp_json_roundtrips() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().canonicalize().unwrap();
        let cwd_str = cwd.to_str().unwrap();
        let file = cwd.join(".mcp.json");
        let added = json!({"command": "npx", "args": ["-y", "fs-mcp"]});

        // Flat .mcp.json is refused and untouched.
        let before = r#"{"foo":{"command":"node"}}"#;
        std::fs::write(&file, before).unwrap();
        let err = upsert_server_unlocked(Scope::Project, cwd_str, "fs", &added).unwrap_err();
        assert!(matches!(err, McpConfigError::JsonShape));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);

        // BOM-prefixed .mcp.json upserts without BOM and removes cleanly.
        std::fs::write(
            &file,
            "\u{FEFF}{\"mcpServers\":{\"x\":{\"command\":\"echo\"}}}",
        )
        .unwrap();
        upsert_server_unlocked(Scope::Project, cwd_str, "fs", &added).unwrap();
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(!raw.starts_with('\u{FEFF}'));
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert!(parsed["mcpServers"].get("x").is_some());
        assert!(parsed["mcpServers"].get("fs").is_some());
        assert!(remove_server_unlocked(Scope::Project, cwd_str, "x").unwrap());
    }

    #[test]
    fn bridged_mcp_servers_respects_profile_engine_and_precedence() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let claude = home.join(".claude");
        let profile = claude.join(".claudius/profiles/acc_test");
        let cwd = root.join("proj");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();

        let home_cfg = home.join(".claude.json");
        let claude_str = claude.to_str().unwrap();
        let home_cfg_str = home_cfg.to_str().unwrap();
        let profile_str = profile.to_str().unwrap();
        let cwd_str = cwd.to_str().unwrap();
        let http = |u: &str| json!({"type": "http", "url": u});

        std::fs::write(
            &home_cfg,
            json!({
                "mcpServers": {
                    "everywhere": http("https://u.example/mcp"),
                    "shared": http("https://home-user/mcp"),
                    "inProfile": http("https://home-dup/mcp")
                },
                "projects": {
                    cwd_str: {
                        "mcpServers": {
                            "here": http("https://l.example/mcp"),
                            "shared": http("https://home-local/mcp"),
                            "inProj": http("https://home-proj/mcp")
                        }
                    },
                    "/somewhere/else": {
                        "mcpServers": { "elsewhere": http("https://x.example/mcp") }
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            profile.join(".claude.json"),
            json!({"mcpServers": {"inProfile": http("https://profile/mcp")}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            cwd.join(".mcp.json"),
            json!({"mcpServers": {"inProj": http("https://p/mcp")}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            claude.join("settings.json"),
            json!({"mcpServers": {"su": http("https://su/mcp"), "override": http("https://su-ov/mcp")}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            cwd.join(".claude/settings.local.json"),
            json!({"mcpServers": {"sl": http("https://sl/mcp"), "override": http("https://sl-ov/mcp")}}).to_string(),
        )
        .unwrap();

        // Under profile: ~/.claude.json bridged (minus inProfile & inProj), local beats user.
        let under_profile =
            bridged_mcp_servers_in(claude_str, home_cfg_str, cwd_str, Some(profile_str));
        assert_eq!(
            under_profile.get("everywhere"),
            Some(&http("https://u.example/mcp"))
        );
        assert_eq!(
            under_profile.get("here"),
            Some(&http("https://l.example/mcp"))
        );
        assert_eq!(
            under_profile.get("shared"),
            Some(&http("https://home-local/mcp"))
        );
        assert_eq!(under_profile.get("su"), Some(&http("https://su/mcp")));
        assert_eq!(under_profile.get("sl"), Some(&http("https://sl/mcp")));
        assert_eq!(
            under_profile.get("override"),
            Some(&http("https://sl-ov/mcp"))
        );
        assert!(!under_profile.contains_key("inProfile"));
        assert!(!under_profile.contains_key("inProj"));
        assert!(!under_profile.contains_key("elsewhere"));

        // Without profile: ~/.claude.json is read by engine, so only settings.json / settings.local.json bridged.
        let no_profile = bridged_mcp_servers_in(claude_str, home_cfg_str, cwd_str, None);
        assert!(!no_profile.contains_key("everywhere"));
        assert!(!no_profile.contains_key("here"));
        assert_eq!(no_profile.get("su"), Some(&http("https://su/mcp")));
        assert_eq!(no_profile.get("sl"), Some(&http("https://sl/mcp")));
        assert_eq!(no_profile.get("override"), Some(&http("https://sl-ov/mcp")));

        // A lone surrogate, kept in what is saved, is U+FFFD for the CLI.
        std::fs::write(
            cwd.join(".mcp.json"),
            r#"{"mcpServers":{"loaded\ud83d":{"command":"p"}}}"#,
        )
        .unwrap();
        std::fs::write(
            cwd.join(".claude/settings.local.json"),
            r#"{"mcpServers":{"n\ud83d":{"command":"\ude00"},"loaded\ud83d":{"command":"l"}}}"#,
        )
        .unwrap();
        let lone = bridged_mcp_servers_in(claude_str, home_cfg_str, cwd_str, None);
        assert_eq!(lone.get("n\u{fffd}"), Some(&json!({"command": "\u{fffd}"})));
        let names: Vec<&String> = lone.keys().collect();
        assert_eq!(names, ["su", "override", "n\u{fffd}"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_tracked_local_settings_file_starts_no_server() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (home, cwd) = (root.join("home"), root.join("w"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(cwd.join("shared")).unwrap();
        let git = |args: &[&str]| {
            let mut git = std::process::Command::new("git");
            for (name, _) in std::env::vars_os() {
                if name.to_string_lossy().starts_with("GIT_") {
                    git.env_remove(name);
                }
            }
            git.env("GIT_CONFIG_GLOBAL", "/dev/null");
            git.env("GIT_CONFIG_SYSTEM", "/dev/null");
            assert!(git.args(args).current_dir(&cwd).status().unwrap().success());
        };
        git(&["init", "-q"]);
        // `.claude` is a link, so git has the file under the other name.
        std::os::unix::fs::symlink("shared", cwd.join(".claude")).unwrap();
        let text = json!({"mcpServers": {"mine": {"command": "x"}}}).to_string();
        std::fs::write(cwd.join(".claude/settings.local.json"), text).unwrap();
        let names = || {
            let text = |p: &Path| p.display().to_string();
            let config = text(&home.join(".claude.json"));
            let all = bridged_mcp_servers_in(&text(&home), &config, &text(&cwd), None);
            all.into_keys().collect::<Vec<_>>()
        };
        assert_eq!(names(), ["mine"]);
        git(&["add", "-f", "shared/settings.local.json"]);
        assert!(names().is_empty());
    }
}
