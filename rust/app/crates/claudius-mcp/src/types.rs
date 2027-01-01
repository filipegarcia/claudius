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

/// `CLI_SCOPE_LABELS[scope]`: servers `claude mcp add` wrote to `~/.claude.json`.
pub fn cli_scope_label(scope: &str) -> Option<&'static str> {
    match scope {
        "user" => Some("User (~/.claude.json)"),
        "project" => Some("Project (.mcp.json)"),
        "local" => Some("Local (~/.claude.json)"),
        _ => None,
    }
}

/// `MCP_OTHER_SCOPE_LABELS[scope]`: labels for servers that don't come from a
/// file Claudius edits (CC 2.1.330).
pub fn other_scope_label(scope: &str) -> Option<&'static str> {
    match scope {
        "claudeai" => Some("claude.ai"),
        "dynamic" => Some("Dynamic"),
        "managed" => Some("Managed"),
        "enterprise" => Some("Enterprise"),
        "sdk" => Some("SDK"),
        "agent" => Some("Agent"),
        _ => None,
    }
}

/// The scope label shown on a row (`ServerRow`, page.tsx:396).
pub fn row_scope_label<'a>(name: &str, scope: &'a str, source: Option<&str>) -> &'a str {
    if name.starts_with("plugin:") {
        return "Plugin";
    }
    if source == Some("claude-json") {
        return cli_scope_label(scope).unwrap_or(scope);
    }
    scope_label(scope)
        .or_else(|| other_scope_label(scope))
        .unwrap_or(scope)
}

/// Where a non-editable server is managed, shown instead of a dead Remove
/// button (`mcpRemoveHint`, useMcp.ts:77, CC 2.1.330).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveHint {
    pub label: &'static str,
    pub title: String,
    pub href: Option<&'static str>,
}

/// `mcpRemoveHint(name, scope)` (useMcp.ts:77).
pub fn mcp_remove_hint(name: &str, scope: &str) -> RemoveHint {
    if scope == "claudeai" || name.starts_with("claude.ai ") {
        return RemoveHint {
            label: "Remove on claude.ai",
            title: "A claude.ai connector, which Claude Code can't remove. To stop using it here, Disable it. To remove it from your account, go to claude.ai/customize/connectors.".into(),
            href: Some("https://claude.ai/customize/connectors"),
        };
    }
    if name.starts_with("plugin:") {
        let plugin = name
            .split(':')
            .nth(1)
            .filter(|s| !s.is_empty())
            .unwrap_or("a plugin");
        return RemoveHint {
            label: "Manage in Plugins",
            title: format!(
                "From the plugin {plugin} — disable or uninstall the plugin to remove it."
            ),
            href: Some("/plugins"),
        };
    }
    if matches!(scope, "user" | "project" | "local") {
        return RemoveHint {
            label: "Not removable here",
            title: format!(
                "Not in a config file Claudius edits. Remove it from a terminal with: claude mcp remove \"{name}\" -s {scope}"
            ),
            href: None,
        };
    }
    let scope_name = other_scope_label(scope).unwrap_or(scope);
    RemoveHint {
        label: "Not removable here",
        title: format!("Comes from {scope_name} configuration, not a file Claudius edits."),
        href: None,
    }
}

/// CC 2.1.349 — an MCP config file that didn't parse; its servers are missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpConfigFileError {
    pub display_path: String,
    pub reason: String,
}

impl McpConfigFileError {
    pub fn from_json(v: &Value) -> McpConfigFileError {
        McpConfigFileError {
            display_path: key_text(v.get("displayPath")),
            reason: key_text(v.get("reason")),
        }
    }
}

/// CC 2.1.330 — one Reconnect press on a /mcp row: the `status_generation`
/// seen at the press (so a refreshed status can be told apart) and the call's
/// error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReconnectAttempt {
    pub before_generation: u64,
    pub error: Option<String>,
}

/// Outcome of `reconnect_outcome` (useMcp.ts:119).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReconnectOutcome {
    pub still_failing: bool,
    pub show_cause: bool,
}

/// `reconnectOutcome(attempt, status)` (useMcp.ts:119): `still_failing` is
/// true once a refreshed status (`status_generation != before_generation`)
/// still reports `failed` or `needs-auth`; `show_cause` is true when that
/// holds or the reconnect call itself failed.
pub fn reconnect_outcome(
    attempt: Option<&ReconnectAttempt>,
    status: Option<&LiveStatus>,
    status_generation: u64,
) -> ReconnectOutcome {
    let Some(attempt) = attempt else {
        return ReconnectOutcome {
            still_failing: false,
            show_cause: false,
        };
    };
    let still_failing = status_generation != attempt.before_generation
        && status.is_some_and(LiveStatus::needs_reconnect);
    ReconnectOutcome {
        still_failing,
        show_cause: attempt.error.is_some() || still_failing,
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
    /// Project server listed in `disabledMcpjsonServers` (CC 2.1.327).
    pub rejected: bool,
    /// Project server no settings file approves (CC 2.1.352).
    pub pending_approval: bool,
    /// `"claude-json"` for servers from `~/.claude.json` (read-only).
    pub source: Option<String>,
    /// Why the engine won't load this entry (CC 2.1.349).
    pub config_errors: Vec<String>,
}

impl ConfiguredServer {
    /// Where the server is kept, as its row says it.
    pub fn place(&self) -> &str {
        row_scope_label(&self.name, &self.scope, self.source.as_deref())
    }

    /// A basic configured server with no warnings, errors, or flags.
    pub fn new(scope: impl Into<String>, name: impl Into<String>, config: Value) -> Self {
        ConfiguredServer {
            scope: scope.into(),
            name: name.into(),
            config,
            warnings: Vec::new(),
            rejected: false,
            pending_approval: false,
            source: None,
            config_errors: Vec::new(),
        }
    }

    /// One `configured[]` entry. `name` is the Map key the page merges by.
    pub fn from_json(v: &Value) -> ConfiguredServer {
        let string_list = |k: &str| match v.get(k) {
            Some(Value::Array(items)) => items.iter().map(|w| js::to_string(Some(w))).collect(),
            _ => Vec::new(),
        };
        ConfiguredServer {
            scope: key_text(v.get("scope")),
            name: key_text(v.get("name")),
            config: v.get("config").cloned().unwrap_or(Value::Null),
            warnings: string_list("warnings"),
            rejected: v.get("rejected").and_then(Value::as_bool).unwrap_or(false),
            pending_approval: v
                .get("pendingApproval")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            source: v.get("source").and_then(Value::as_str).map(str::to_owned),
            config_errors: string_list("configErrors"),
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

/// `ServerRow`'s transport tag (page.tsx:345): `http` / `sse` / `ws` by
/// `type`, else `stdio` when `command` is a non-empty string, else `?`.
/// Safe on malformed non-object configs (CC 2.1.349).
pub fn transport_tag(config: &Value) -> String {
    let Some(obj) = config.as_object() else {
        return "?".into();
    };
    match obj.get("type") {
        Some(Value::String(t)) if matches!(t.as_str(), "http" | "sse" | "ws") => t.clone(),
        _ if obj
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty()) =>
        {
            "stdio".into()
        }
        _ => "?".into(),
    }
}

/// `ServerRow`'s target line (page.tsx:351): the non-empty string `url`, else
/// `` `${command} ${args.join(" ")}`.trim() `` (keeping only string args);
/// empty draws nothing. Safe on malformed non-object configs (CC 2.1.349).
pub fn target_line(config: &Value) -> String {
    let Some(obj) = config.as_object() else {
        return String::new();
    };
    if let Some(Value::String(url)) = obj.get("url")
        && !url.is_empty()
    {
        return url.clone();
    }
    let command = obj.get("command").and_then(Value::as_str).unwrap_or("");
    let args = match obj.get("args") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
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

/// Placeholder for redacted secret header / env values (CC 2.1.346,
/// `lib/shared/mcp-redact.ts`).
pub const MCP_REDACTED: &str = "[REDACTED]";

/// `redactMcpConfigSecrets(config)` (`lib/shared/mcp-redact.ts`): replaces
/// every value under plain-object `headers` and `env` with `"[REDACTED]"`,
/// keeping keys and leaving all other fields (`headersHelper`, `url`,
/// `command`, `args`, etc.) untouched. Non-objects pass through unchanged.
pub fn redact_mcp_config_secrets(config: &Value) -> Value {
    let Some(obj) = config.as_object() else {
        return config.clone();
    };
    let mut out = obj.clone();
    for field in ["headers", "env"] {
        if let Some(Value::Object(record)) = obj.get(field) {
            let mut redacted = Map::with_capacity(record.len());
            for k in record.keys() {
                redacted.insert(k.clone(), Value::String(MCP_REDACTED.into()));
            }
            out.insert(field.into(), Value::Object(redacted));
        }
    }
    Value::Object(out)
}

/// `JSON.stringify(server.config, null, 2)`, the "Raw config" block
/// (`undefined` for a missing config prints nothing), with `headers` and `env`
/// values redacted to `"[REDACTED]"` (CC 2.1.346).
pub fn raw_config(config: &Value) -> String {
    js::stringify_pretty(&redact_mcp_config_secrets(config))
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
    /// Unparseable MCP config files (CC 2.1.349).
    pub config_file_errors: Vec<McpConfigFileError>,
    /// `d.status ?? []`.
    pub status: Vec<LiveStatus>,
    /// Whether `d.status` was non-null (a live status list was returned for
    /// the requested session, CC 2.1.327).
    pub has_status: bool,
    /// `d.statusError`, shown when it is a non-empty string.
    pub status_error: Option<String>,
}

impl McpList {
    /// The answer's body (`{cwd, configured, configFileErrors, status, statusError}`).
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
                .chain(&list("sameName"))
                .map(ConfiguredServer::from_json)
                .collect(),
            config_file_errors: list("configFileErrors")
                .iter()
                .map(McpConfigFileError::from_json)
                .collect(),
            status: list("status").iter().map(LiveStatus::from_json).collect(),
            has_status: o.get("status").is_some_and(|v| !v.is_null()),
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
    /// Whether the server is in a file Claudius edits (`configured` minus
    /// `source == "claude-json"`, CC 2.1.330).
    pub editable: bool,
    /// Chats use another server of this name: where that one is kept.
    pub not_used: Option<String>,
}

impl Row {
    /// What the page keeps the row's state under: the name for the server
    /// in use, the name and where it is kept for another of that name.
    pub fn key(&self) -> String {
        match &self.not_used {
            None => self.server.name.clone(),
            Some(_) => format!("{}\u{0}{}", self.server.name, self.server.place()),
        }
    }
}

/// Which of the servers of one name a chat uses, lowest first: what Claude
/// Code loads itself (`~/.claude.json` for the folder, `.mcp.json`,
/// `~/.claude.json`), then what Claudius hands it
/// (`bridged_mcp_servers_in`).
fn rank(s: &ConfiguredServer) -> u8 {
    match (s.source.as_deref(), s.scope.as_str()) {
        (Some("claude-json"), "local") => 0,
        (_, "project") => 1,
        (Some("claude-json"), _) => 2,
        (_, "local") => 3,
        _ => 4,
    }
}

/// The list's rows: one per configured server, those of one name together
/// with the one in use first and the others saying which that is. The live
/// status is the used one's; a status with no configured server becomes a
/// row of its own; sorted by `localeCompare` of the name (stable).
pub fn merge(configured: &[ConfiguredServer], status: &[LiveStatus]) -> Vec<Row> {
    let mut servers: Vec<&ConfiguredServer> = Vec::new();
    for s in configured {
        let same = |o: &&ConfiguredServer| o.name == s.name && o.place() == s.place();
        match servers.iter().position(same) {
            Some(i) => servers[i] = s,
            None => servers.push(s),
        }
    }
    servers.sort_by_key(|s| rank(s));
    let mut rows: Vec<Row> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for s in servers {
        let used = index.get(&s.name).map(|&i| rows[i].server.place());
        if used.is_none() {
            index.insert(s.name.clone(), rows.len());
        }
        rows.push(Row {
            editable: s.source.as_deref() != Some("claude-json"),
            server: s.clone(),
            status: None,
            not_used: used.map(str::to_owned),
        });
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
                    server: ConfiguredServer::new(
                        scope,
                        st.name.clone(),
                        serde_json::json!({"command": ""}),
                    ),
                    status: Some(st.clone()),
                    editable: false,
                    not_used: None,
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
