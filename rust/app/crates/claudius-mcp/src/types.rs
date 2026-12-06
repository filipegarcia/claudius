//! What the page reads, as `lib/client/useMcp.ts` types it
//! (`ConfiguredServer`, `LiveStatus`), kept close to the JSON: the fields
//! the page only tests for truthiness or prints stay [`Value`]s, read the
//! way React reads them ([`react_text`], [`js::truthy`]).
//!
//! The row helpers are page.tsx's: the scope labels (`SCOPE_LABELS`), the
//! status tones (`STATUS_TONES`), the transport tag and the target line of
//! `ServerRow`, and `mcpToolUiResourceUri`.

use claudius_agent::js;
use serde_json::{Map, Value};

/// `McpScope`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    User,
    Project,
    Local,
}

impl Scope {
    /// The form's `<select>` order (`project`, `user`, `local`).
    pub const FORM_ORDER: [Scope; 3] = [Scope::Project, Scope::User, Scope::Local];

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::User => "user",
            Scope::Project => "project",
            Scope::Local => "local",
        }
    }

    pub fn parse(s: &str) -> Option<Scope> {
        match s {
            "user" => Some(Scope::User),
            "project" => Some(Scope::Project),
            "local" => Some(Scope::Local),
            _ => None,
        }
    }

    /// The form's `<option>` text.
    pub fn option_label(self) -> &'static str {
        match self {
            Scope::Project => "project (.mcp.json)",
            Scope::User => "user (settings.json)",
            Scope::Local => "local (settings.local.json)",
        }
    }
}

/// `SCOPE_LABELS[scope]`: `None` (`undefined`) for a scope it doesn't name
/// (a live-only row takes the CLI's `scope`, e.g. `dynamic`).
pub fn scope_label(scope: &str) -> Option<&'static str> {
    match scope {
        "user" => Some("User (~/.claude)"),
        "project" => Some("Project (.mcp.json)"),
        "local" => Some("Local (.claude/settings.local.json)"),
        _ => None,
    }
}

/// `confirm(\`Remove MCP server "${name}" from ${SCOPE_LABELS[scope]}?\`)`:
/// an unnamed scope prints `undefined`, as the template literal does.
pub fn remove_message(name: &str, scope: &str) -> String {
    format!(
        "Remove MCP server \"{name}\" from {}?",
        scope_label(scope).unwrap_or("undefined")
    )
}

/// A configured server (`ConfiguredServer`).
#[derive(Clone, Debug, PartialEq)]
pub struct ConfiguredServer {
    /// `McpScope` from the route; a live-only row's is the CLI's `scope`
    /// (`(st.scope as McpScope) ?? "user"`), which can be anything.
    pub scope: String,
    pub name: String,
    pub config: Value,
    /// `warnings ?? []`.
    pub warnings: Vec<String>,
}

impl ConfiguredServer {
    /// One `configured[]` entry. `name` is the Map key the page merges by.
    pub fn from_json(v: &Value) -> ConfiguredServer {
        ConfiguredServer {
            scope: key_text(v.get("scope")),
            name: key_text(v.get("name")),
            config: v.get("config").cloned().unwrap_or(Value::Null),
            warnings: match v.get("warnings") {
                Some(Value::Array(items)) => items.iter().map(|w| js::to_string(Some(w))).collect(),
                _ => Vec::new(),
            },
        }
    }
}

/// A server's live status (`LiveStatus`), one entry of the CLI's
/// `mcpServerStatus()` list.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveStatus {
    pub name: String,
    /// `connected` / `failed` / `needs-auth` / `pending` / `disabled`, as
    /// the CLI wrote it.
    pub status: Value,
    pub server_info: Option<Value>,
    pub error: Option<Value>,
    pub scope: Option<Value>,
    /// `tools` when it is an array.
    pub tools: Option<Vec<Tool>>,
    pub source: Option<Value>,
}

impl LiveStatus {
    pub fn from_json(v: &Value) -> LiveStatus {
        let field = |k: &str| v.get(k).cloned();
        LiveStatus {
            name: key_text(v.get("name")),
            status: v.get("status").cloned().unwrap_or(Value::Null),
            server_info: field("serverInfo"),
            error: field("error"),
            scope: field("scope"),
            tools: v
                .get("tools")
                .and_then(Value::as_array)
                .map(|items| items.iter().map(Tool::from_json).collect()),
            source: field("source"),
        }
    }

    /// `status.status` when it is a string.
    pub fn status_str(&self) -> Option<&str> {
        self.status.as_str()
    }

    /// `failed` or `needs-auth`: what "Reconnect all" retries.
    pub fn needs_reconnect(&self) -> bool {
        matches!(self.status_str(), Some("failed" | "needs-auth"))
    }

    pub fn is_disabled(&self) -> bool {
        self.status_str() == Some("disabled")
    }

    /// `status.tools?.length > 0`: the tools to list.
    pub fn listed_tools(&self) -> &[Tool] {
        self.tools.as_deref().unwrap_or(&[])
    }

    /// `status?.source` when truthy: the badge's text, and whether it is
    /// `"sdk"` (the accent tone).
    pub fn source_badge(&self) -> Option<(String, bool)> {
        let s = self.source.as_ref().filter(|s| js::truthy(s))?;
        Some((react_text(s), s.as_str() == Some("sdk")))
    }

    /// `status.serverInfo`, when truthy: `name` and `version` as React
    /// prints them.
    pub fn server_info_text(&self) -> Option<(String, String)> {
        let info = self.server_info.as_ref().filter(|i| js::truthy(i))?;
        Some((
            react_text_opt(info.get("name")),
            react_text_opt(info.get("version")),
        ))
    }

    /// `status?.error`, when truthy, as React prints it.
    pub fn error_text(&self) -> Option<String> {
        self.error
            .as_ref()
            .filter(|e| js::truthy(e))
            .map(react_text)
    }
}

/// One of a server's tools.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: Option<Value>,
    pub meta: Option<Value>,
}

impl Tool {
    pub fn from_json(v: &Value) -> Tool {
        Tool {
            name: react_text_opt(v.get("name")),
            description: v.get("description").cloned(),
            meta: v.get("_meta").cloned(),
        }
    }

    /// `t.description` when truthy, as React prints it.
    pub fn description_text(&self) -> Option<String> {
        self.description
            .as_ref()
            .filter(|d| js::truthy(d))
            .map(react_text)
    }

    /// `mcpToolUiResourceUri(t._meta)`.
    pub fn ui_resource_uri(&self) -> Option<String> {
        ui_resource_uri(self.meta.as_ref())
    }
}

/// `mcpToolUiResourceUri(meta)` (page.tsx:46): `meta.ui.resourceUri`, else
/// the deprecated flat `meta["ui/resourceUri"]`, when it is a `ui://`
/// string.
pub fn ui_resource_uri(meta: Option<&Value>) -> Option<String> {
    let meta = meta.filter(|m| js::truthy(m))?;
    // `meta.ui` on a string or a number is `undefined`.
    let obj = meta.as_object()?;
    if let Some(Value::Object(ui)) = obj.get("ui")
        && let Some(Value::String(uri)) = ui.get("resourceUri")
        && uri.starts_with("ui://")
    {
        return Some(uri.clone());
    }
    match obj.get("ui/resourceUri") {
        Some(Value::String(flat)) if flat.starts_with("ui://") => Some(flat.clone()),
        _ => None,
    }
}

/// A status badge's tone (`STATUS_TONES`): a Tailwind palette name for the
/// colored ones (`text-<c>-300 bg-<c>-500/10 border-<c>-500/30`), or the
/// page's muted panel look for `disabled`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Palette(&'static str),
    Muted,
}

/// `STATUS_TONES[status.status]`: `None` for a status it doesn't name (no
/// tone class, the plain badge).
pub fn status_tone(status: &Value) -> Option<Tone> {
    match status.as_str()? {
        "connected" => Some(Tone::Palette("emerald")),
        "failed" => Some(Tone::Palette("red")),
        "needs-auth" => Some(Tone::Palette("amber")),
        "pending" => Some(Tone::Palette("sky")),
        "disabled" => Some(Tone::Muted),
        _ => None,
    }
}

/// `ServerRow`'s transport tag: `http` / `sse` by `type`, else `stdio` when
/// there is a (truthy) `command`, else `?`.
pub fn transport_tag(config: &Value) -> String {
    match config.get("type") {
        Some(Value::String(t)) if t == "http" || t == "sse" => t.clone(),
        _ if config.get("command").is_some_and(js::truthy) => "stdio".into(),
        _ => "?".into(),
    }
}

/// `ServerRow`'s target line: the (truthy) `url`, else
/// `` `${command ?? ""} ${(args ?? []).join(" ")}`.trim() ``; empty draws
/// nothing. `args` that isn't an array reads as none (the TS throws).
pub fn target_line(config: &Value) -> String {
    if let Some(url) = config.get("url").filter(|u| js::truthy(u)) {
        return react_text(url);
    }
    let command = match config.get("command") {
        None | Some(Value::Null) => String::new(),
        Some(c) => js::to_string(Some(c)),
    };
    let args = match config.get("args") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|a| match a {
                Value::Null => String::new(),
                a => js::to_string(Some(a)),
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    js::trim(&format!("{command} {args}")).to_owned()
}

/// Text as HTML lays it out (`white-space: normal`): each run of ASCII
/// whitespace one space.
pub fn collapse_whitespace(s: &str) -> String {
    s.split([' ', '\t', '\n', '\r', '\u{c}'])
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `JSON.stringify(server.config, null, 2)`, the "Raw config" block
/// (`undefined` for a missing config prints nothing).
pub fn raw_config(config: &Value) -> String {
    js::stringify_pretty(config)
}

/// A value as a React child prints it: a string as is, a number as JS
/// prints it, `null` / booleans as nothing; an object or array (which React
/// can't render) as `String(v)`.
pub fn react_text(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(_) => String::new(),
        v => js::to_string(Some(v)),
    }
}

fn react_text_opt(v: Option<&Value>) -> String {
    v.map(react_text).unwrap_or_default()
}

/// A JSON value used as a Map key or a URL part: `String(v)`, `""` when
/// missing.
fn key_text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js::to_string(Some(v)),
    }
}

/// `GET /api/mcp`'s answer as `useMcp` keeps it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct McpList {
    pub configured: Vec<ConfiguredServer>,
    /// `d.status ?? []`.
    pub status: Vec<LiveStatus>,
    /// `d.statusError`, shown when it is a non-empty string.
    pub status_error: Option<String>,
}

impl McpList {
    /// The answer's body (`{cwd, configured, status, statusError}`).
    pub fn from_json(d: &Value) -> McpList {
        let empty = Map::new();
        let o = d.as_object().unwrap_or(&empty);
        let list = |k: &str| match o.get(k) {
            Some(Value::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        McpList {
            configured: list("configured")
                .iter()
                .map(ConfiguredServer::from_json)
                .collect(),
            status: list("status").iter().map(LiveStatus::from_json).collect(),
            // The route writes a string or `null`.
            status_error: match o.get("statusError") {
                Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            },
        }
    }
}

/// One row of the list: a configured server and its live status, or a
/// live-only server (`config: {command: ""}`).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub server: ConfiguredServer,
    pub status: Option<LiveStatus>,
}

/// The page's `merged` (page.tsx:93): the configured servers by name (a
/// later one of the same name replaces the earlier), each given its live
/// status; a status with no configured server becomes a row of its own;
/// sorted by `localeCompare` of the name (stable).
pub fn merge(configured: &[ConfiguredServer], status: &[LiveStatus]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for s in configured {
        let row = Row {
            server: s.clone(),
            status: None,
        };
        match index.get(&s.name) {
            Some(&i) => rows[i] = row,
            None => {
                index.insert(s.name.clone(), rows.len());
                rows.push(row);
            }
        }
    }
    for st in status {
        match index.get(&st.name) {
            Some(&i) => rows[i].status = Some(st.clone()),
            None => {
                // `(st.scope as McpScope) ?? "user"`.
                let scope = match &st.scope {
                    None | Some(Value::Null) => "user".to_owned(),
                    Some(s) => js::to_string(Some(s)),
                };
                index.insert(st.name.clone(), rows.len());
                rows.push(Row {
                    server: ConfiguredServer {
                        scope,
                        name: st.name.clone(),
                        config: serde_json::json!({"command": ""}),
                        warnings: Vec::new(),
                    },
                    status: Some(st.clone()),
                });
            }
        }
    }
    rows.sort_by(|a, b| claudius_core::collate::locale_compare(&a.server.name, &b.server.name));
    rows
}

/// `needsReconnectCount`: the statuses (not the rows) that failed or need
/// authentication.
pub fn needs_reconnect_count(status: &[LiveStatus]) -> usize {
    status.iter().filter(|s| s.needs_reconnect()).count()
}
