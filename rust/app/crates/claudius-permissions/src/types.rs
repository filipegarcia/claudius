//! The JSON as the Permissions page reads it, its labels and its pure
//! rules, each citing the TS line it ports.

use claudius_agent::js;
use serde_json::{Map, Value};

/// `Scope` (usePermissions.ts:6): a settings file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    User,
    Project,
    Local,
}

impl Scope {
    /// `SCOPES`' order (page.tsx:21).
    pub const ALL: [Scope; 3] = [Scope::User, Scope::Project, Scope::Local];

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::User => "user",
            Scope::Project => "project",
            Scope::Local => "local",
        }
    }

    /// The scope button's label (page.tsx:22-24).
    pub fn label(self) -> &'static str {
        match self {
            Scope::User => "User",
            Scope::Project => "Project",
            Scope::Local => "Local",
        }
    }

    /// The file it names, the button's `title` and the line beside the
    /// buttons (page.tsx:22-24, :161).
    pub fn path(self) -> &'static str {
        match self {
            Scope::User => "~/.claude/settings.json",
            Scope::Project => ".claude/settings.json",
            Scope::Local => ".claude/settings.local.json",
        }
    }
}

/// `RuleKind` (usePermissions.ts:5): a rule list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuleKind {
    Allow,
    Ask,
    Deny,
}

impl RuleKind {
    /// `KINDS`' order (page.tsx:27).
    pub const ALL: [RuleKind; 3] = [RuleKind::Allow, RuleKind::Ask, RuleKind::Deny];

    pub fn as_str(self) -> &'static str {
        match self {
            RuleKind::Allow => "allow",
            RuleKind::Ask => "ask",
            RuleKind::Deny => "deny",
        }
    }

    /// The column's header (page.tsx:28-30).
    pub fn label(self) -> &'static str {
        match self {
            RuleKind::Allow => "Allow",
            RuleKind::Ask => "Ask",
            RuleKind::Deny => "Deny",
        }
    }

    /// The column's `tone` palette: `border-<p>-500/30 bg-<p>-500/5
    /// text-<p>-200` (page.tsx:28-30).
    pub fn palette(self) -> &'static str {
        match self {
            RuleKind::Allow => "emerald",
            RuleKind::Ask => "amber",
            RuleKind::Deny => "red",
        }
    }
}

/// `ScopeToggle`'s side (components/nav/ScopeToggle.tsx:6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IaScope {
    Workspace,
    Account,
}

impl IaScope {
    pub fn label(self) -> &'static str {
        match self {
            IaScope::Workspace => "Workspace",
            IaScope::Account => "Account",
        }
    }

    /// `visibleScopes` (page.tsx:92): the user file on the account side,
    /// the project and local files on the workspace side.
    pub fn scopes(self) -> &'static [Scope] {
        match self {
            IaScope::Account => &[Scope::User],
            IaScope::Workspace => &[Scope::Project, Scope::Local],
        }
    }
}

/// The account side's tabs (page.tsx:60, :170-174).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Rules,
    AutoMode,
}

impl Tab {
    pub const ALL: [Tab; 2] = [Tab::Rules, Tab::AutoMode];

    /// The `data-testid` suffix.
    pub fn id(self) -> &'static str {
        match self {
            Tab::Rules => "rules",
            Tab::AutoMode => "auto-mode",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tab::Rules => "Rules",
            Tab::AutoMode => "Auto mode",
        }
    }
}

/// `SYNTAX_HINTS` (page.tsx:35).
pub const SYNTAX_HINTS: [(&str, &str); 8] = [
    ("Bash", "all Bash commands"),
    ("Bash(npm run *)", "wildcard match"),
    ("Read", "all reads"),
    ("Read(./src/**)", "path-scoped (gitignore syntax)"),
    ("Edit(./src/**/*.ts)", "edits to TS files"),
    ("WebFetch(domain:example.com)", "domain whitelist"),
    ("mcp__server__tool", "specific MCP tool"),
    // CC 2.1.352 — deny/ask rules on one MCP tool's parameter.
    (
        "mcp__server__tool(param:value)",
        "deny/ask on one MCP parameter",
    ),
];

/// One scope's rules and flags (usePermissions.ts:8-19).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeRules {
    pub allow: Vec<String>,
    pub ask: Vec<String>,
    pub deny: Vec<String>,
    pub block_reads_outside_working_directories: bool,
    pub block_writes_outside_working_directories: bool,
    pub deny_instead_of_prompting: bool,
}

impl ScopeRules {
    pub fn list(&self, kind: RuleKind) -> &Vec<String> {
        match kind {
            RuleKind::Allow => &self.allow,
            RuleKind::Ask => &self.ask,
            RuleKind::Deny => &self.deny,
        }
    }

    pub fn list_mut(&mut self, kind: RuleKind) -> &mut Vec<String> {
        match kind {
            RuleKind::Allow => &mut self.allow,
            RuleKind::Ask => &mut self.ask,
            RuleKind::Deny => &mut self.deny,
        }
    }

    pub fn flag(&self, flag: Flag) -> bool {
        match flag {
            Flag::BlockReads => self.block_reads_outside_working_directories,
            Flag::BlockWrites => self.block_writes_outside_working_directories,
            Flag::DenyInsteadOfPrompting => self.deny_instead_of_prompting,
        }
    }

    pub fn set_flag(&mut self, flag: Flag, on: bool) {
        match flag {
            Flag::BlockReads => self.block_reads_outside_working_directories = on,
            Flag::BlockWrites => self.block_writes_outside_working_directories = on,
            Flag::DenyInsteadOfPrompting => self.deny_instead_of_prompting = on,
        }
    }
}

/// `ScopedRules` (usePermissions.ts:8): the three files' rules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopedRules {
    pub user: ScopeRules,
    pub project: ScopeRules,
    pub local: ScopeRules,
    /// Why managed rules may be missing.
    pub managed_not_read: Option<String>,
}

impl ScopedRules {
    pub fn get(&self, scope: Scope) -> &ScopeRules {
        match scope {
            Scope::User => &self.user,
            Scope::Project => &self.project,
            Scope::Local => &self.local,
        }
    }

    pub fn get_mut(&mut self, scope: Scope) -> &mut ScopeRules {
        match scope {
            Scope::User => &mut self.user,
            Scope::Project => &mut self.project,
            Scope::Local => &mut self.local,
        }
    }
}

/// A rule list as the page holds it: `data[scope]?.[kind] ?? []`. A
/// non-array is read as no rules, and a non-string rule through
/// `String()` (the page would print it).
fn rule_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(items)) => items
            .iter()
            .map(|r| match r {
                Value::String(s) => s.clone(),
                r => js::to_string(Some(r)),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The GET's normalization (usePermissions.ts:60-85): each scope's lists
/// `?? []`, the two block flags `?? false` (the checkbox reads them as
/// truthy), `denyInsteadOfPrompting === true`. A `null` body is the
/// TypeError `data.user` throws.
pub fn scoped_rules_from_json(data: &Value) -> Result<ScopedRules, String> {
    if data.is_null() {
        return Err("Cannot read properties of null (reading 'user')".into());
    }
    let one = |name: &str| {
        let s = data.get(name);
        let field = |k: &str| s.and_then(|s| s.get(k));
        ScopeRules {
            allow: rule_list(field("allow")),
            ask: rule_list(field("ask")),
            deny: rule_list(field("deny")),
            block_reads_outside_working_directories: field("blockReadsOutsideWorkingDirectories")
                .is_some_and(js::truthy),
            block_writes_outside_working_directories: field("blockWritesOutsideWorkingDirectories")
                .is_some_and(js::truthy),
            deny_instead_of_prompting: field("denyInsteadOfPrompting") == Some(&Value::Bool(true)),
        }
    };
    Ok(ScopedRules {
        user: one("user"),
        project: one("project"),
        local: one("local"),
        managed_not_read: data
            .get("managedNotRead")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// The three checkboxes above the rule syntax card (page.tsx:205-285).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    BlockReads,
    BlockWrites,
    /// Account side only, and always the user file (page.tsx:260).
    DenyInsteadOfPrompting,
}

impl Flag {
    /// The settings key it patches.
    pub fn key(self) -> &'static str {
        match self {
            Flag::BlockReads => "blockReadsOutsideWorkingDirectories",
            Flag::BlockWrites => "blockWritesOutsideWorkingDirectories",
            Flag::DenyInsteadOfPrompting => "denyInsteadOfPrompting",
        }
    }

    /// The `data-testid`.
    pub fn id(self) -> &'static str {
        match self {
            Flag::BlockReads => "block-reads-outside-working-dirs",
            Flag::BlockWrites => "block-writes-outside-working-dirs",
            Flag::DenyInsteadOfPrompting => "deny-instead-of-prompting",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Flag::BlockReads => "Block reads outside working directories",
            Flag::BlockWrites => "Block writes outside working directories",
            Flag::DenyInsteadOfPrompting => "Deny instead of prompting",
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            Flag::BlockReads => {
                "Refuse Read/Grep/Glob/LSP file access outside this session's working directories, in every permission mode. Enabled in any scope applies everywhere."
            }
            Flag::BlockWrites => {
                "Refuse Write/Edit/NotebookEdit file access outside this session's working directories, in every permission mode. No allow rule lifts it. Enabled in any scope applies everywhere."
            }
            Flag::DenyInsteadOfPrompting => {
                "A tool call that would wait for your approval is denied and the turn continues. Permission cards, questions and plan approval stop appearing and MCP input requests are cancelled; only allow rules, the permission mode, auto mode and PermissionRequest hooks still let calls through. Saved in ~/.claude/settings.json, so it also applies to the terminal CLI."
            }
        }
    }
}

// ---- the auto-mode tab ----------------------------------------------------------

/// The `$defaults` sentinel (page.tsx:474).
pub const DEFAULTS: &str = "$defaults";

/// One `autoMode.*` list (page.tsx:425-452).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Environment,
    Allow,
    SoftDeny,
    HardDeny,
}

impl Section {
    pub const ALL: [Section; 4] = [
        Section::Environment,
        Section::Allow,
        Section::SoftDeny,
        Section::HardDeny,
    ];

    /// The `AutoModeConfig` key.
    pub fn key(self) -> &'static str {
        match self {
            Section::Environment => "environment",
            Section::Allow => "allow",
            Section::SoftDeny => "soft_deny",
            Section::HardDeny => "hard_deny",
        }
    }

    /// The `id` its `data-testid`s derive from.
    pub fn id(self) -> &'static str {
        match self {
            Section::Environment => "environment",
            Section::Allow => "allow",
            Section::SoftDeny => "soft-deny",
            Section::HardDeny => "hard-deny",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Section::Environment => "Environment",
            Section::Allow => "Allow",
            Section::SoftDeny => "Soft deny",
            Section::HardDeny => "Hard deny",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Section::Environment => {
                "What the classifier treats as inside your trust boundary \u{2014} repos, buckets, domains, services. One entry per line, in plain prose."
            }
            Section::Allow => {
                "Exceptions to the soft-deny rules below \u{2014} routine actions the classifier should stop flagging."
            }
            Section::SoftDeny => {
                "Destructive actions the classifier blocks unless your message states the exact intent."
            }
            Section::HardDeny => {
                "Unconditional boundaries \u{2014} never overridden by allow rules or stated intent."
            }
        }
    }

    pub fn index(self) -> usize {
        match self {
            Section::Environment => 0,
            Section::Allow => 1,
            Section::SoftDeny => 2,
            Section::HardDeny => 3,
        }
    }
}

/// `AutoModeTab`'s card text (page.tsx:399-402).
pub const AUTO_MODE_TITLE: &str = "Auto mode classifier configuration";
pub const AUTO_MODE_INTRO: &str = "Auto mode routes tool calls through a server-side classifier instead of asking you. These sections tell it what to trust \u{2014} the classifier's own judgment isn't something Claudius can override, only inform. Saved to ";
/// The reset `confirm()` (page.tsx:388).
pub const RESET_CONFIRM: &str = "Reset auto mode to defaults? This clears your Environment / Allow / Soft deny / Hard deny lists and reverts the classifier to its built-in configuration.";
/// The textarea's placeholder (page.tsx:521).
pub const SECTION_PLACEHOLDER: &str = "One rule per line, in plain prose\u{2026}";
pub const CLASSIFY_ALL_SHELL_TITLE: &str = "Classify all shell commands";
pub const CLASSIFY_ALL_SHELL_NOTE: &str = "Suspend every Bash/PowerShell allow rule while Auto mode is active so all shell commands go through the classifier \u{2014} safer, but more classifier calls. Off by default.";

/// `hasConfig` (page.tsx:371): a list with a `length`, or a
/// `classifyAllShell` key at all.
pub fn has_config(config: &Map<String, Value>) -> bool {
    Section::ALL.iter().any(|s| match config.get(s.key()) {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::String(t)) => !t.is_empty(),
        _ => false,
    }) || config.contains_key("classifyAllShell")
}

/// `config.classifyAllShell === true` (page.tsx:414).
pub fn classify_all_shell(config: &Map<String, Value>) -> bool {
    config.get("classifyAllShell") == Some(&Value::Bool(true))
}

/// Whether Claude Code adds its built-in rules to the list (`keepDefaults`,
/// page.tsx:474): it holds `"$defaults"`, or nothing is listed. Only an
/// array is a list here (the TS's `.filter` throws on anything else).
pub fn keep_defaults(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Array(a)) => a.is_empty() || a.iter().any(|v| v.as_str() == Some(DEFAULTS)),
        None | Some(Value::Null) => true,
        _ => false,
    }
}

/// `(value ?? []).filter((v) => v !== "$defaults").join("\n")`
/// (page.tsx:475, :483): `join`'s `String()` per item, `null` empty.
pub fn custom_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::Array(a)) => a
            .iter()
            .filter(|v| v.as_str() != Some(DEFAULTS))
            .map(|v| match v {
                Value::Null => String::new(),
                v => js::to_string(Some(v)),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// `commit`'s lines (page.tsx:491): split on `\n`, each JS-trimmed, the
/// empty ones dropped.
pub fn commit_lines(draft: &str) -> Vec<String> {
    draft
        .split('\n')
        .map(js::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `onSave(nextKeepDefaults ? ["$defaults", ...lines] : lines)`
/// (page.tsx:496).
pub fn saved_list(lines: &[String], keep: bool) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len() + 1);
    if keep {
        out.push(DEFAULTS.to_owned());
    }
    out.extend(lines.iter().cloned());
    out
}

/// `data.autoMode ?? {}` (useAutoMode.ts:32): a non-object reads as no
/// configuration.
pub fn auto_mode_from_json(data: &Value) -> Map<String, Value> {
    match data.get("autoMode") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

// ---- recent denials -------------------------------------------------------------

/// `RecentDenial` (useRecentDenials.ts:6).
#[derive(Clone, Debug, PartialEq)]
pub struct RecentDenial {
    pub tool_name: String,
    pub reason_type: String,
    /// `at` as `new Date(at)` reads it: epoch ms, `None` for an
    /// "Invalid Date".
    pub at: Option<f64>,
}

/// What React prints for `{v}`: a string or number as text, nothing for
/// `null` / `undefined` / a boolean.
fn printed(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(n @ Value::Number(_)) => js::to_string(Some(n)),
        _ => String::new(),
    }
}

/// `Array.isArray(body.denials) ? body.denials : []`
/// (useRecentDenials.ts:54).
pub fn denials_from_json(body: &Value) -> Vec<RecentDenial> {
    let Some(Value::Array(items)) = body.get("denials") else {
        return Vec::new();
    };
    items
        .iter()
        .map(|d| RecentDenial {
            tool_name: printed(d.get("toolName")),
            reason_type: printed(d.get("reasonType")),
            at: match d.get("at") {
                Some(Value::Number(n)) => n.as_f64(),
                // `new Date(null)` is the epoch.
                Some(Value::Null) => Some(0.0),
                _ => None,
            },
        })
        .collect()
}

/// `new Date(at).toLocaleTimeString([], { hour: "2-digit", minute:
/// "2-digit" })` in en-US (page.tsx:344): `02:05 PM`.
pub fn denial_time<Tz: chrono::TimeZone>(at: Option<f64>, tz: &Tz) -> String {
    // `Date` holds ±8.64e15 ms.
    let Some(ms) = at.filter(|ms| ms.is_finite() && ms.abs() <= 8.64e15) else {
        return "Invalid Date".into();
    };
    match tz.timestamp_millis_opt(ms.trunc() as i64).single() {
        Some(t) => t.naive_local().format("%I:%M %p").to_string(),
        None => "Invalid Date".into(),
    }
}

/// The live session the page reads denials from (page.tsx:73-75): an
/// array's session whose `cwd` is the workspace's, or the first session
/// when there's no workspace (`cwd` empty); `None` for anything else.
pub fn pick_session(sessions: &Value, cwd: &str) -> Option<String> {
    let Value::Array(arr) = sessions else {
        return None;
    };
    let found = if cwd.is_empty() {
        arr.first()
    } else {
        arr.iter()
            .find(|s| s.get("cwd").and_then(Value::as_str) == Some(cwd))
    }?;
    match found.get("id")? {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        v => Some(js::to_string(Some(v))),
    }
}

/// The empty denials line (page.tsx:330).
pub const NO_DENIALS: &str = "No permission denials recorded for this session.";
/// The empty column line (page.tsx:574).
pub const NO_RULES: &str = "No rules in this scope.";
