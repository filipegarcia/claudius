//! The JSON the Agents page reads (`AgentFile`, `lib/server/agents.ts:9`,
//! and the SDK's loaded agents), the labels and texts it shows, and the
//! per-row helpers it runs: the search's haystack (page.tsx:346-353) and
//! the meta badges (page.tsx:394-422).

use claudius_agent::js;
use claudius_core::js_string;
use serde_json::Value;

pub use claudius_core::agents::AgentScope;

/// `SCOPE_LABELS[scope]` (page.tsx:13).
pub fn scope_label(scope: AgentScope) -> &'static str {
    match scope {
        AgentScope::User => "User (~/.claude/agents)",
        AgentScope::Project => "Project (.claude/agents)",
    }
}

/// The header's `ScopeToggle` (components/nav/ScopeToggle.tsx:6): which
/// agent scope the list shows (page.tsx:235: `account` the user scope,
/// `workspace` the project one). `useState<IaScope>("workspace")`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IaScope {
    #[default]
    Workspace,
    Account,
}

impl IaScope {
    /// The agent scope this side shows.
    pub fn agent_scope(self) -> AgentScope {
        match self {
            IaScope::Account => AgentScope::User,
            IaScope::Workspace => AgentScope::Project,
        }
    }

    /// The toggle's labels (`workspaceLabel` / `accountLabel` defaults).
    pub fn label(self) -> &'static str {
        match self {
            IaScope::Workspace => "Workspace",
            IaScope::Account => "Account",
        }
    }
}

/// What React prints for `{v}`: nothing for `null` and booleans, a string
/// as is, a number as JS prints it, an array's items one after the other.
/// An object makes React throw; it prints `[object Object]` here.
pub fn react_text(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(_) => String::new(),
        Value::Array(items) => items.iter().map(react_text).collect(),
        v => js::to_string(Some(v)),
    }
}

/// `{fm.x && <…>{fm.x}</…>}`: the text when the value is truthy.
fn shown_if_truthy(v: Option<&Value>) -> Option<String> {
    v.filter(|v| js::truthy(v)).map(react_text)
}

/// JS `Math.round` (halves up) for a finite number.
pub fn math_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// An `AgentFile` as `GET /api/agents` sends it.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentFile {
    pub scope: AgentScope,
    /// The filename without `.md` (the agent's identity).
    pub name: String,
    pub path: String,
    pub frontmatter: Value,
    pub body: String,
    pub raw: String,
}

impl AgentFile {
    /// Reads one file of a listing; its `scope` falls back to the
    /// listing's (the route always sends the same).
    pub fn from_json(v: &Value, listing: AgentScope) -> AgentFile {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        AgentFile {
            scope: v["scope"]
                .as_str()
                .and_then(AgentScope::parse)
                .unwrap_or(listing),
            name: s("name"),
            path: s("path"),
            frontmatter: v.get("frontmatter").cloned().unwrap_or(Value::Null),
            body: s("body"),
            raw: s("raw"),
        }
    }

    /// `fm.<key>` (`undefined` off an object).
    pub fn fm(&self, key: &str) -> Option<&Value> {
        js::prop(Some(&self.frontmatter), key)
    }

    /// `fm.description` when truthy (page.tsx:439).
    pub fn description(&self) -> Option<String> {
        shown_if_truthy(self.fm("description"))
    }

    /// `fm.model` when truthy (page.tsx:435).
    pub fn model(&self) -> Option<String> {
        shown_if_truthy(self.fm("model"))
    }

    /// `fm.tools` when it is a non-empty array, each item as React prints
    /// it (page.tsx:444).
    pub fn tools(&self) -> Vec<String> {
        match self.fm("tools") {
            Some(Value::Array(items)) => items.iter().map(react_text).collect(),
            _ => Vec::new(),
        }
    }

    /// The row's meta badges, in the page's order (page.tsx:396-422).
    pub fn meta_badges(&self) -> Vec<String> {
        let mut out = Vec::new();
        // `fm.effort != null`
        if let Some(e) = self.fm("effort").filter(|v| !v.is_null()) {
            out.push(format!("effort {}", js::to_string(Some(e))));
        }
        if self.fm("background") == Some(&Value::Bool(true)) {
            out.push("background".into());
        }
        // SDK 0.3.271's `omitClaudeMd`.
        if self.fm("omitClaudeMd") == Some(&Value::Bool(true)) {
            out.push("no CLAUDE.md".into());
        }
        if let Some(m) = self.fm("memory").filter(|v| js::truthy(v)) {
            out.push(format!("mem:{}", js::to_string(Some(m))));
        }
        if self.fm("isolation").and_then(Value::as_str) == Some("worktree") {
            out.push("worktree".into());
        }
        // `typeof fm.maxTurns === "number"`
        if let Some(n) = self.fm("maxTurns").and_then(Value::as_f64) {
            out.push(format!("\u{2264}{} turns", js::number_to_string(n)));
        }
        // SDK 0.3.296's `autoCompactWindow`, when a positive number.
        if let Some(n) = self
            .fm("autoCompactWindow")
            .and_then(Value::as_f64)
            .filter(|n| *n > 0.0)
        {
            let shown = if n >= 1000.0 {
                format!("{}k", js::number_to_string(math_round(n / 1000.0)))
            } else {
                js::number_to_string(n)
            };
            out.push(format!("compact@{shown}"));
        }
        // CC 2.1.248's `experimental.cacheTtl`, when a non-empty string.
        if let Some(ttl) = js::prop(self.fm("experimental"), "cacheTtl")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        {
            out.push(format!("cache {ttl}"));
        }
        // The value itself is pushed (and printed by React).
        if let Some(p) = self.fm("permissionMode").filter(|v| js::truthy(v)) {
            out.push(react_text(p));
        }
        if let Some(Value::Array(skills)) = self.fm("skills")
            && !skills.is_empty()
        {
            let n = skills.len();
            out.push(format!("{n} skill{}", if n == 1 { "" } else { "s" }));
        }
        if let Some(m) = self.fm("mcpServers").filter(|v| js::truthy(v)) {
            // `Array.isArray(m) ? m.length : Object.keys(m).length`: a
            // string's keys are its UTF-16 indices, a number's or a
            // boolean's none.
            let n = match m {
                Value::Array(a) => a.len(),
                Value::Object(o) => o.len(),
                Value::String(s) => js_string::len16(s),
                _ => 0,
            };
            if n > 0 {
                out.push(format!("{n} mcp"));
            }
        }
        out
    }

    /// Whether the row stays under the search `q` (already trimmed and
    /// lower-cased): `` `${f.name} ${fm.description ?? ""} ${fm.model ?? ""}
    /// ${tools.join(" ")}`.toLowerCase().includes(q) `` (page.tsx:347-352).
    pub fn matches(&self, q: &str) -> bool {
        let or_empty = |v: Option<&Value>| match v {
            None | Some(Value::Null) => String::new(),
            v => js::to_string(v),
        };
        let tools = match self.fm("tools") {
            Some(Value::Array(items)) => items
                .iter()
                .map(|t| or_empty(Some(t)))
                .collect::<Vec<_>>()
                .join(" "),
            _ => String::new(),
        };
        let hay = format!(
            "{} {} {} {tools}",
            self.name,
            or_empty(self.fm("description")),
            or_empty(self.fm("model"))
        );
        js_string::to_lower(&hay).contains(q)
    }
}

/// One scope's listing: `{ scope, files }`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeFiles {
    pub scope: AgentScope,
    pub files: Vec<AgentFile>,
}

/// The reply's `scopes` (`setScopes(d.scopes)`): each listing whose scope
/// is known (the route sends `user` then `project`). `Err` is the
/// `TypeError` reading it throws; past a `null` reply the TS page would
/// crash on rendering a `scopes` that isn't an array, which shows as the
/// header's error here.
pub fn scopes_from_json(d: &Value) -> Result<Vec<ScopeFiles>, String> {
    if d.is_null() {
        return Err("Cannot read properties of null (reading 'scopes')".into());
    }
    let scopes = match js::prop(Some(d), "scopes") {
        Some(Value::Array(a)) => a,
        None => return Err("Cannot read properties of undefined (reading 'filter')".into()),
        Some(Value::Null) => return Err("Cannot read properties of null (reading 'filter')".into()),
        Some(_) => return Err("scopes.filter is not a function".into()),
    };
    Ok(scopes
        .iter()
        .filter_map(|s| {
            let scope = AgentScope::parse(s["scope"].as_str()?)?;
            Some(ScopeFiles {
                scope,
                files: s["files"]
                    .as_array()
                    .map(|fs| fs.iter().map(|f| AgentFile::from_json(f, scope)).collect())
                    .unwrap_or_default(),
            })
        })
        .collect())
}

/// One of the SDK's loaded agents (`LoadedAgent`, page.tsx:26), as the
/// banner's list prints it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedAgent {
    pub name: String,
    /// `a.model` when truthy.
    pub model: Option<String>,
    /// `a.description` when truthy.
    pub description: Option<String>,
}

impl LoadedAgent {
    pub fn from_json(v: &Value) -> LoadedAgent {
        LoadedAgent {
            name: v.get("name").map(react_text).unwrap_or_default(),
            model: shown_if_truthy(v.get("model")),
            description: shown_if_truthy(v.get("description")),
        }
    }
}

/// `Array.isArray(d.agents) ? d.agents : []` (page.tsx:130).
pub fn loaded_agents_from_json(d: &Value) -> Result<Vec<LoadedAgent>, String> {
    if d.is_null() {
        return Err("Cannot read properties of null (reading 'agents')".into());
    }
    Ok(match js::prop(Some(d), "agents") {
        Some(Value::Array(a)) => a.iter().map(LoadedAgent::from_json).collect(),
        _ => Vec::new(),
    })
}

/// The banner with no live session in this workspace (page.tsx:297).
pub const NO_SESSION: &str =
    "Start a chat session in this workspace to see the agents the SDK has loaded.";

/// The banner while the SDK's list loads (page.tsx:302).
pub const LOADING_SDK: &str = "Loading SDK-reported agents\u{2026}";

/// The banner's failure line (page.tsx:300).
pub fn sdk_unavailable(error: &str) -> String {
    format!("SDK agents unavailable: {error}")
}

/// The banner's toggle (page.tsx:315): "SDK reports 3 agents loaded for
/// this session" (JSX joins its two lines with a space).
pub fn sdk_reports(n: usize) -> String {
    format!(
        "SDK reports {n} agent{} loaded for this session",
        if n == 1 { "" } else { "s" }
    )
}

/// The banner's empty list (page.tsx:321).
pub const NONE: &str = "None.";

/// The empty editor pane (page.tsx:534).
pub const PICK_AN_AGENT: &str = "Pick an agent on the left, or create a new one.";

/// The isolation toggle's label and tooltip (page.tsx:492-504).
pub const ISOLATED_WORKTREE: &str = "Isolated worktree";
pub const ISOLATED_WORKTREE_TITLE: &str =
    "Run this agent in a temporary git worktree (isolation: worktree)";

/// `prompt()`'s message (page.tsx:212) and default.
pub const CREATE_PROMPT: &str = "New agent name (filename, no extension):";
pub const CREATE_DEFAULT: &str = "my-agent";

/// `alert()` on a refused name (page.tsx:215).
pub const CREATE_NAME_RULE: &str = "Name must be alphanumeric, dots, dashes, underscores.";

/// `/^[\w.\-]+$/.test(name)` (page.tsx:214): the create prompt's rule
/// (`agents.ts`'s own, as `claudius_core::agents` ports it).
pub fn is_creatable_name(name: &str) -> bool {
    claudius_core::agents::is_name(name)
}

/// The delete `confirm()` (page.tsx:200).
pub fn delete_message(scope: AgentScope, name: &str) -> String {
    format!("Delete agent \"{name}\" from {}?", scope_label(scope))
}

/// `TEMPLATE` (page.tsx:32): a new agent's file.
pub const TEMPLATE: &str = "---
name: my-agent
description: One-line description of when to use this agent
tools: [Read, Grep, Glob, Bash]
model: claude-opus-4-7
# Optional advanced fields (uncomment as needed):
# effort: high                 # low | medium | high | xhigh | max
# maxTurns: 20                 # cap agentic round-trips before stopping
# autoCompactWindow: 100000    # token count at which this subagent auto-compacts (can only lower the inherited window)
# background: false            # run as a non-blocking background task when invoked
# omitClaudeMd: false          # run without user/project/local CLAUDE.md files (managed policy files still load)
# memory: project              # user | project | local \u{2014} auto-load agent memory
# isolation: worktree         # run the agent in a temporary git worktree (isolated copy of the repo)
# permissionMode: default      # default | acceptEdits | bypassPermissions | plan | dontAsk
# skills: [pdf, docx]          # preload these skills into the agent's context
# disallowedTools: [Bash]      # explicitly remove tools from the inherited set
# experimental:                # advanced/experimental options (object form)
#   cacheTtl: 1h               # 5m | 1h \u{2014} prompt-cache TTL for this agent's turns
# mcpServers:                  # object form (or a flat list of server names)
#   my-server:
#     command: node
#     args: [./server.js]
---

You are a focused subagent. Describe how it should behave here.
";

/// `TEMPLATE.replace("name: my-agent", `name: ${name}`)` (page.tsx:225):
/// the first occurrence only. The name passed the create rule, so it holds
/// no `$` replacement pattern.
pub fn template_for(name: &str) -> String {
    TEMPLATE.replacen("name: my-agent", &format!("name: {name}"), 1)
}
