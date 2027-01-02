//! The JSON the Hooks page reads (`ScopedHooks`, `lib/server/hooks.ts:10`),
//! the event table it lists (`HOOK_EVENTS`, `CATEGORY_LABELS`,
//! `CATEGORY_ORDER`, `lib/shared/hook-events.ts:55-140`), the `onFailure`
//! rules (hook-events.ts:224-271) and how a saved handler reads on screen
//! (page.tsx:271-366).
//!
//! The event names and the agent-hook rules are `claudius_core::hooks`'
//! (the server's port of the same file); the display metadata is only the
//! page's, so it lives here.

use claudius_agent::js;
use claudius_core::hooks as core_hooks;
use serde_json::Value;

/// `SettingsScope` (`lib/server/settings.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsScope {
    User,
    Project,
    Local,
}

impl SettingsScope {
    /// `listAll`'s order (hooks.ts:24).
    pub const ALL: [SettingsScope; 3] = [
        SettingsScope::User,
        SettingsScope::Project,
        SettingsScope::Local,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SettingsScope::User => "user",
            SettingsScope::Project => "project",
            SettingsScope::Local => "local",
        }
    }

    pub fn parse(s: &str) -> Option<SettingsScope> {
        match s {
            "user" => Some(SettingsScope::User),
            "project" => Some(SettingsScope::Project),
            "local" => Some(SettingsScope::Local),
            _ => None,
        }
    }

    /// `SCOPE_LABELS[scope]` (page.tsx:40).
    pub fn label(self) -> &'static str {
        match self {
            SettingsScope::User => "User",
            SettingsScope::Project => "Project",
            SettingsScope::Local => "Local",
        }
    }
}

/// The header's `ScopeToggle` (components/nav/ScopeToggle.tsx:6),
/// `useState<IaScope>("workspace")` (page.tsx:50).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IaScope {
    #[default]
    Workspace,
    Account,
}

impl IaScope {
    /// The toggle's labels (`workspaceLabel` / `accountLabel` defaults).
    pub fn label(self) -> &'static str {
        match self {
            IaScope::Workspace => "Workspace",
            IaScope::Account => "Account",
        }
    }

    /// The scope bar's buttons (page.tsx:148): `account` the user scope,
    /// `workspace` the project and local ones.
    pub fn tabs(self) -> &'static [SettingsScope] {
        match self {
            IaScope::Account => &[SettingsScope::User],
            IaScope::Workspace => &[SettingsScope::Project, SettingsScope::Local],
        }
    }
}

/// `HookCategory` (hook-events.ts:41).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HookCategory {
    Tool,
    Permission,
    Session,
    User,
    Agent,
    Compaction,
    Model,
    Context,
    Elicitation,
    Fs,
    Other,
}

impl HookCategory {
    /// `CATEGORY_ORDER` (hook-events.ts:127).
    pub const ORDER: [HookCategory; 11] = [
        HookCategory::Tool,
        HookCategory::Permission,
        HookCategory::Session,
        HookCategory::User,
        HookCategory::Agent,
        HookCategory::Compaction,
        HookCategory::Model,
        HookCategory::Context,
        HookCategory::Elicitation,
        HookCategory::Fs,
        HookCategory::Other,
    ];

    /// `CATEGORY_LABELS[cat]` (hook-events.ts:113).
    pub fn label(self) -> &'static str {
        match self {
            HookCategory::Tool => "Tool lifecycle",
            HookCategory::Permission => "Permissions",
            HookCategory::Session => "Session lifecycle",
            HookCategory::User => "User input",
            HookCategory::Agent => "Subagents & tasks",
            HookCategory::Compaction => "Compaction",
            HookCategory::Model => "Model switching",
            HookCategory::Context => "Context & config",
            HookCategory::Elicitation => "Elicitation",
            HookCategory::Fs => "Worktrees & files",
            HookCategory::Other => "Other",
        }
    }

    /// The category's id, for test selectors.
    pub fn id(self) -> &'static str {
        match self {
            HookCategory::Tool => "tool",
            HookCategory::Permission => "permission",
            HookCategory::Session => "session",
            HookCategory::User => "user",
            HookCategory::Agent => "agent",
            HookCategory::Compaction => "compaction",
            HookCategory::Model => "model",
            HookCategory::Context => "context",
            HookCategory::Elicitation => "elicitation",
            HookCategory::Fs => "fs",
            HookCategory::Other => "other",
        }
    }
}

/// `HookEventSpec` (hook-events.ts:43).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookEventSpec {
    pub name: &'static str,
    pub category: HookCategory,
    pub description: &'static str,
    pub matcher_hint: Option<&'static str>,
    pub can_block: bool,
}

const fn spec(
    name: &'static str,
    category: HookCategory,
    description: &'static str,
    matcher_hint: Option<&'static str>,
    can_block: bool,
) -> HookEventSpec {
    HookEventSpec {
        name,
        category,
        description,
        matcher_hint,
        can_block,
    }
}

use HookCategory as C;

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

/// `HOOK_EVENTS` (hook-events.ts:56), in its order (the page lists each
/// category's events in it, and the form's Event select offers them in it).
pub const HOOK_EVENTS: [HookEventSpec; 35] = [
    spec(
        "PreToolUse",
        C::Tool,
        "Before any tool execution. Can deny.",
        Some("tool name (e.g. Bash, Read) or regex"),
        true,
    ),
    spec(
        "PostToolUse",
        C::Tool,
        "After successful tool execution. Can assert classifierContext to inform the auto-mode permission classifier.",
        Some("tool name or regex"),
        false,
    ),
    spec(
        "PostToolUseFailure",
        C::Tool,
        "After a tool execution that failed.",
        Some("tool name or regex"),
        false,
    ),
    spec(
        "PostToolBatch",
        C::Tool,
        "After a batch of tool calls in one assistant turn.",
        None,
        false,
    ),
    spec(
        "PreSkillShellCommand",
        C::Tool,
        "Before a skill or slash command runs an inline shell command as it loads. Can deny (deny, ask and defer all block it). Claude Code 2.1.331 and older show a dialog at start for a settings file naming it.",
        Some("Bash | PowerShell"),
        true,
    ),
    spec(
        "PermissionRequest",
        C::Permission,
        "When Claude requests permission to use a tool.",
        Some("tool name"),
        true,
    ),
    spec(
        "PermissionDenied",
        C::Permission,
        "After a permission request is denied.",
        None,
        false,
    ),
    spec(
        "SessionStart",
        C::Session,
        "When a session is created or resumed.",
        Some("startup | resume | clear | compact | fork"),
        false,
    ),
    spec(
        "SessionEnd",
        C::Session,
        "When a session ends.",
        None,
        false,
    ),
    spec(
        "Setup",
        C::Session,
        "First-run setup before a session begins.",
        None,
        false,
    ),
    spec(
        "Stop",
        C::Session,
        "When the assistant finishes a turn (idle).",
        None,
        true,
    ),
    spec(
        "StopFailure",
        C::Session,
        "When the assistant fails mid-turn (timeout/error).",
        None,
        false,
    ),
    spec(
        "Interrupt",
        C::Session,
        "When an interrupt ends the main conversation's turn (Esc, Ctrl+C, a denied permission, a rewind). Input says who stopped it (source: user | session | system), why (reason) and how it arrived (via). Doesn't fire where the work goes on by itself or Claude Code is exiting. Output is ignored.",
        None,
        false,
    ),
    spec(
        "UserPromptSubmit",
        C::User,
        "When the user submits a prompt. Can rewrite or block.",
        None,
        true,
    ),
    spec(
        "UserPromptExpansion",
        C::User,
        "When the user prompt is expanded (skills, slash commands).",
        None,
        false,
    ),
    spec(
        "SubagentStart",
        C::Agent,
        "When a subagent starts.",
        None,
        false,
    ),
    spec(
        "SubagentStop",
        C::Agent,
        "When a subagent finishes.",
        None,
        false,
    ),
    spec(
        "TaskCreated",
        C::Agent,
        "When a Task tool spawns a subagent.",
        None,
        false,
    ),
    spec(
        "TaskCompleted",
        C::Agent,
        "When a Task tool subagent completes.",
        None,
        false,
    ),
    spec(
        "TeammateIdle",
        C::Agent,
        "When a multi-agent teammate goes idle.",
        None,
        false,
    ),
    spec(
        "PreCompact",
        C::Compaction,
        "Before context compaction.",
        Some("manual | auto"),
        true,
    ),
    spec(
        "PostCompact",
        C::Compaction,
        "After context compaction completes.",
        None,
        false,
    ),
    spec(
        "PreModelSwitch",
        C::Model,
        "Before the model changes mid-session (command, picker, or sdk). Can allow, deny, or ask for confirmation \u{2014} a headless session refuses when asked.",
        Some("command | picker | sdk"),
        true,
    ),
    spec(
        "PostModelSwitch",
        C::Model,
        "After the model changes mid-session (command, picker, sdk, automatic fallback, or resume). Can inject additionalContext for the new model's next request.",
        Some("command | picker | sdk | auto | resume"),
        false,
    ),
    spec(
        "ConfigChange",
        C::Context,
        "When settings.json is modified mid-session.",
        None,
        false,
    ),
    spec(
        "CwdChanged",
        C::Context,
        "When the working directory changes.",
        None,
        false,
    ),
    spec(
        "InstructionsLoaded",
        C::Context,
        "When CLAUDE.md / rules are (re)loaded.",
        None,
        false,
    ),
    spec(
        "Elicitation",
        C::Elicitation,
        "When an MCP server requests structured user input.",
        None,
        false,
    ),
    spec(
        "ElicitationResult",
        C::Elicitation,
        "When elicitation finishes.",
        None,
        false,
    ),
    spec(
        "WorktreeCreate",
        C::Fs,
        "When a git worktree is created from Claude.",
        None,
        false,
    ),
    spec(
        "WorktreeRemove",
        C::Fs,
        "When a git worktree is removed.",
        None,
        false,
    ),
    spec(
        "FileChanged",
        C::Fs,
        "When a watched file changes on disk.",
        None,
        false,
    ),
    spec(
        "DirectoryAdded",
        C::Fs,
        "When a new working directory is registered mid-session (/add-dir or the SDK's register_repo_root control request).",
        Some("slash_command | register_repo_root"),
        false,
    ),
    spec(
        "MessageDisplay",
        C::Other,
        "When a message is about to be rendered to the user (last chance to rewrite).",
        None,
        false,
    ),
    spec(
        "Notification",
        C::Other,
        "Idle / waiting / permission-requested system notifications.",
        None,
        false,
    ),
];

/// The event's row of [`HOOK_EVENTS`].
pub fn event_spec(name: &str) -> Option<&'static HookEventSpec> {
    HOOK_EVENTS.iter().find(|s| s.name == name)
}

/// `AGENT_HANDLER_DISALLOWED_EVENTS` (hook-events.ts:219): events on which
/// the engine refuses to run an `agent` handler.
pub const AGENT_HANDLER_DISALLOWED_EVENTS: [&str; 2] =
    ["PermissionRequest", "PreSkillShellCommand"];

/// `PROMPT_HANDLER_DISALLOWED_EVENTS` (hook-events.ts:227): events on which
/// the engine refuses to run a `prompt` handler (SDK 0.3.332).
pub const PROMPT_HANDLER_DISALLOWED_EVENTS: [&str; 1] = ["PreSkillShellCommand"];

/// `agentHandlerAllowed(event)` (hook-events.ts:267).
pub fn agent_handler_allowed(event: &str) -> bool {
    !AGENT_HANDLER_DISALLOWED_EVENTS.contains(&event)
}

/// `promptHandlerAllowed(event)` (hook-events.ts:272).
pub fn prompt_handler_allowed(event: &str) -> bool {
    !PROMPT_HANDLER_DISALLOWED_EVENTS.contains(&event)
}

/// `handlerTypeAllowed(type, event)` (hook-events.ts:277).
pub fn handler_type_allowed(t: HandlerType, event: &str) -> bool {
    match t {
        HandlerType::Agent => agent_handler_allowed(event),
        HandlerType::Prompt => prompt_handler_allowed(event),
        _ => true,
    }
}

/// `HandlerType` (hook-events.ts:146).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HandlerType {
    Command,
    Http,
    Prompt,
    Agent,
    McpTool,
}

impl HandlerType {
    pub fn as_str(self) -> &'static str {
        match self {
            HandlerType::Command => "command",
            HandlerType::Http => "http",
            HandlerType::Prompt => "prompt",
            HandlerType::Agent => "agent",
            HandlerType::McpTool => "mcp_tool",
        }
    }

    pub fn parse(s: &str) -> Option<HandlerType> {
        match s {
            "command" => Some(HandlerType::Command),
            "http" => Some(HandlerType::Http),
            "prompt" => Some(HandlerType::Prompt),
            "agent" => Some(HandlerType::Agent),
            "mcp_tool" => Some(HandlerType::McpTool),
            _ => None,
        }
    }

    /// The form's "Handler type" options for `event` (page.tsx:621-629):
    /// `prompt` and `agent` only where the engine runs them.
    pub fn options(event: &str) -> Vec<HandlerType> {
        let mut out = vec![HandlerType::Command, HandlerType::Http];
        if prompt_handler_allowed(event) {
            out.push(HandlerType::Prompt);
        }
        if agent_handler_allowed(event) {
            out.push(HandlerType::Agent);
        }
        out.push(HandlerType::McpTool);
        out
    }
}

/// `HookOnFailure` (hook-events.ts:185): `"block"`, and `"continue"` since
/// CC 2.1.353.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HookOnFailure {
    Continue,
    Block,
}

impl HookOnFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            HookOnFailure::Continue => "continue",
            HookOnFailure::Block => "block",
        }
    }
}

/// `handlerSupportsOnFailure(type)` (hook-events.ts:289): `command`,
/// `http`, and `mcp_tool` (CC 2.1.328).
pub fn handler_supports_on_failure(t: &str) -> bool {
    t == "command" || t == "http" || t == "mcp_tool"
}

/// `ON_FAILURE_IGNORED_EVENTS` (hook-events.ts:305).
pub const ON_FAILURE_IGNORED_EVENTS: [&str; 4] =
    ["Stop", "SubagentStop", "TaskCompleted", "TeammateIdle"];

/// `MCP_TOOL_ON_FAILURE_IGNORED_EVENTS` (hook-events.ts:317, CC 2.1.328).
pub const MCP_TOOL_ON_FAILURE_IGNORED_EVENTS: [&str; 6] = [
    "Setup",
    "SessionStart",
    "Stop",
    "SubagentStop",
    "TaskCompleted",
    "TeammateIdle",
];

/// `onFailureIgnoredEvents(type)` (hook-events.ts:324).
pub fn on_failure_ignored_events(t: &str) -> &'static [&'static str] {
    if t == "mcp_tool" {
        &MCP_TOOL_ON_FAILURE_IGNORED_EVENTS
    } else {
        &ON_FAILURE_IGNORED_EVENTS
    }
}

/// `OnFailureIgnoredReason` (hook-events.ts:243).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnFailureIgnored {
    Async,
    AsyncRewake,
    Event,
}

impl OnFailureIgnored {
    pub fn as_str(self) -> &'static str {
        match self {
            OnFailureIgnored::Async => "async",
            OnFailureIgnored::AsyncRewake => "asyncRewake",
            OnFailureIgnored::Event => "event",
        }
    }
}

/// `onFailureBlockIgnoredReason(opts)` (hook-events.ts:258): why
/// `onFailure: "block"` has no effect, `None` when it takes effect or isn't
/// set. A background command hook first, then the event.
pub fn on_failure_block_ignored_reason(
    t: &str,
    event: Option<&str>,
    block: bool,
    async_: bool,
    async_rewake: bool,
) -> Option<OnFailureIgnored> {
    if !block || !handler_supports_on_failure(t) {
        return None;
    }
    if t == "command" {
        if async_ {
            return Some(OnFailureIgnored::Async);
        }
        if async_rewake {
            return Some(OnFailureIgnored::AsyncRewake);
        }
    }
    if event.is_some_and(|e| on_failure_ignored_events(t).contains(&e)) {
        return Some(OnFailureIgnored::Event);
    }
    None
}

/// A saved handler's `type`, when a string.
fn handler_type(h: &Value) -> Option<&str> {
    h.get("type").and_then(Value::as_str)
}

/// `handlerBlocksOnFailure(h)` (hook-events.ts:222): a `command` / `http`
/// handler with `onFailure === "block"`.
pub fn handler_blocks_on_failure(h: &Value) -> bool {
    handler_type(h).is_some_and(handler_supports_on_failure)
        && h.get("onFailure").and_then(Value::as_str) == Some("block")
}

/// `handlerContinuesOnFailure(h)` (hook-events.ts:301, CC 2.1.353): a
/// `command` / `http` / `mcp_tool` handler explicitly fail-open
/// (`onFailure === "continue"`). Since CC 2.1.354 an unset one goes ahead
/// too (an `mcp_tool` one after a retry); the chip marks the explicit choice.
pub fn handler_continues_on_failure(h: &Value) -> bool {
    handler_type(h).is_some_and(handler_supports_on_failure)
        && h.get("onFailure").and_then(Value::as_str) == Some("continue")
}

/// `isLegacyAgentHook(h)` (hook-events.ts:193).
pub fn is_legacy_agent_hook(h: &Value) -> bool {
    core_hooks::is_legacy_agent_hook(h)
}

/// `legacyAgentHookName(h)` (hook-events.ts:246).
pub fn legacy_agent_hook_name(h: &Value) -> Option<&str> {
    core_hooks::legacy_agent_hook_name(h)
}

/// `isLegacyMcpToolHook(h)` (hook-events.ts:260, CC 2.1.328): an `mcp_tool`
/// hook saved without a string `server` or with the old `arguments` key.
pub fn is_legacy_mcp_tool_hook(h: &Value) -> bool {
    match h {
        Value::Object(map) => {
            map.get("type").and_then(Value::as_str) == Some("mcp_tool")
                && (!matches!(map.get("server"), Some(Value::String(_)))
                    || map.contains_key("arguments"))
        }
        _ => false,
    }
}

/// What React prints for `{value}`: a string as is, a number as JS prints
/// it, an array its items' texts run together; `null`, `undefined` and
/// booleans print nothing. (An object throws in React; the page never
/// gets here with one but a hand-edited file could: it prints nothing.)
pub fn react_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(n @ Value::Number(_)) => js::to_string(Some(n)),
        Some(Value::Array(items)) => items.iter().map(|i| react_text(Some(i))).collect(),
        _ => String::new(),
    }
}

/// `s.slice(0, n)` over UTF-16 units; a surrogate pair cut in half leaves
/// its lone high half, which draws as U+FFFD.
pub fn slice16(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for c in s.chars() {
        let w = c.len_utf16();
        if units + w > n {
            if units < n {
                out.push('\u{FFFD}');
            }
            break;
        }
        out.push(c);
        units += w;
    }
    out
}

/// A `ScopedHooks` (hooks.ts:10) as `GET /api/hooks` sends it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopedHooks {
    pub scope: SettingsScope,
    /// The settings file (`title={sc?.path}`, `active?.path ?? "—"`).
    pub path: Option<String>,
    /// `!!disableAllHooks`.
    pub disable_all_hooks: bool,
    /// The scope's `hooks`: event name to matcher groups (kept as sent).
    pub hooks: Value,
}

impl ScopedHooks {
    /// Reads one scope of the reply; `None` when its `scope` isn't one of
    /// the three (the page's `find` never matches such an entry).
    pub fn from_json(v: &Value) -> Option<ScopedHooks> {
        Some(ScopedHooks {
            scope: SettingsScope::parse(v.get("scope")?.as_str()?)?,
            path: match v.get("path") {
                None | Some(Value::Null) => None,
                p => Some(react_text(p)),
            },
            disable_all_hooks: v.get("disableAllHooks").is_some_and(js::truthy),
            hooks: v.get("hooks").cloned().unwrap_or(Value::Null),
        })
    }

    /// `active?.hooks?.[event]`: the event's entry.
    pub fn entry(&self, event: &str) -> Option<&Value> {
        match &self.hooks {
            Value::Object(m) => m.get(event),
            _ => None,
        }
    }

    /// The event's groups as the expanded row lists them (an array entry's
    /// items; anything else lists nothing).
    pub fn groups(&self, event: &str) -> &[Value] {
        match self.entry(event) {
            Some(Value::Array(items)) => items,
            _ => &[],
        }
    }

    /// `groups.length` of the event's row: see [`entry_len`].
    pub fn count(&self, event: &str) -> usize {
        entry_len(self.entry(event))
    }

    /// `Object.values(sc.hooks).reduce((n, a) => n + (a?.length ?? 0), 0)`
    /// (page.tsx:150, :78): every key's entry, known event or not.
    pub fn total(&self) -> usize {
        match &self.hooks {
            Value::Object(m) => m.values().map(|v| entry_len(Some(v))).sum(),
            Value::Array(items) => items.iter().map(|v| entry_len(Some(v))).sum(),
            _ => 0,
        }
    }
}

/// An event entry's `.length`: an array's items, a string's UTF-16 units;
/// anything else counts 0 (`?? 0`; an object's own `length` key isn't
/// mirrored).
pub fn entry_len(v: Option<&Value>) -> usize {
    match v {
        Some(Value::Array(items)) => items.len(),
        Some(Value::String(s)) => s.encode_utf16().count(),
        _ => 0,
    }
}

/// The reply's `scopes`, each entry with a known scope. `Err` is the text
/// of what the TS throws: `d.scopes` of `null`, and the first render's
/// `hooks.scopes.find` of a missing or non-array `scopes` (the TS page
/// crashes there; here it is the header's error).
pub fn scopes_from_json(d: &Value) -> Result<Vec<ScopedHooks>, String> {
    if d.is_null() {
        return Err("Cannot read properties of null (reading 'scopes')".into());
    }
    match d.get("scopes") {
        Some(Value::Array(items)) => Ok(items.iter().filter_map(ScopedHooks::from_json).collect()),
        None | Some(Value::Null) => {
            Err("Cannot read properties of undefined (reading 'find')".into())
        }
        Some(_) => Err("hooks.scopes.find is not a function".into()),
    }
}

/// A group's matcher as the row shows it (page.tsx:275): `""` for the
/// empty string, `*` when absent.
pub fn matcher_text(group: &Value) -> String {
    match group.get("matcher") {
        Some(Value::String(s)) if s.is_empty() => "\"\"".into(),
        None | Some(Value::Null) => "*".into(),
        m => react_text(m),
    }
}

/// What is wrong with a saved group's matcher on `event`, and why.
pub fn matcher_problem(event: &str, group: &Value) -> Option<(&'static str, String)> {
    let matcher = group.get("matcher").and_then(Value::as_str)?;
    if matcher.is_empty() || matcher == "*" {
        return None;
    }
    if !claudius_core::hooks::matcher_allowed(event) {
        return Some((
            "ignored",
            format!("{event} has no matcher: these hooks run every time"),
        ));
    }
    let server = claudius_core::hooks::server_only_matcher(event, matcher)?;
    Some((
        "matches no tool",
        format!("{server} is no tool's name. For every tool of that server: {server}__.*"),
    ))
}

/// A group's handlers (`g.hooks`): an array's items, else none.
pub fn group_handlers(group: &Value) -> &[Value] {
    match group.get("hooks") {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

/// How a piece of a handler's line is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceKind {
    /// `[type]` in the accent.
    Type,
    /// The handler's own text (command, method + url, prompt, tool, the
    /// legacy agent's name).
    Text,
    /// A muted flag after it (`ml-2 text-[var(--muted)]`).
    Muted,
    /// An amber warning badge.
    Warn,
}

/// One piece of a handler's line (page.tsx:288-365), with its tooltip and
/// the TS `data-testid` where it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub kind: PieceKind,
    pub text: String,
    pub title: Option<String>,
    pub test_id: Option<&'static str>,
}

impl Piece {
    fn new(kind: PieceKind, text: impl Into<String>) -> Piece {
        Piece {
            kind,
            text: text.into(),
            title: None,
            test_id: None,
        }
    }

    fn title(mut self, t: impl Into<String>) -> Piece {
        self.title = Some(t.into());
        self
    }

    fn test_id(mut self, id: &'static str) -> Piece {
        self.test_id = Some(id);
        self
    }
}

/// The legacy agent badge's tooltip (page.tsx:303).
pub const LEGACY_AGENT_TITLE: &str = "Saved in an old shape ({agent: name}) with no prompt \u{2014} Claude Code skips it when loading settings, so it never runs. Remove it and add it again with what to verify.";
/// The disallowed handler badge's tooltip (page.tsx:324).
pub fn handler_disallowed_title(t: &str) -> String {
    format!("The engine won't run a {t} hook on this event \u{2014} use command or http")
}
/// The legacy `mcp_tool` (no server) badge's tooltip (page.tsx:341).
pub const LEGACY_MCP_NO_SERVER_TITLE: &str = "Saved in an old shape with no server \u{2014} Claude Code skips it when loading settings, so it never runs. Remove it and add it again with its server and tool.";
/// The legacy `mcp_tool` (`arguments` key) badge's tooltip (page.tsx:342).
pub const LEGACY_MCP_ARGUMENTS_TITLE: &str = "Saved with an \"arguments\" key Claude Code doesn't read (it reads \"input\") \u{2014} the tool is called without them. Remove it and add it again.";
/// The `onFailure=block` flag's tooltip for command/http (page.tsx:386).
pub const ON_FAILURE_TITLE: &str =
    "If this hook can't start, times out, or exits with an unexpected code, the action is blocked";
/// The `onFailure=block` flag's tooltip for `mcp_tool` (page.tsx:385).
pub const ON_FAILURE_MCP_TOOL_TITLE: &str = "If the server isn't connected or signed in, or the call times out, errors or answers with invalid JSON, the action is blocked";
/// The ignored `onFailure` badge's tooltip for a background hook
/// (page.tsx:374).
pub const ON_FAILURE_ASYNC_TITLE: &str = "A background hook can't block the action \u{2014} it has already proceeded by the time the hook fails";
/// The `onFailure=continue` chip's tooltip for `mcp_tool` (page.tsx:403,
/// CC 2.1.353).
pub const ON_FAILURE_CONTINUE_MCP_TOOL_TITLE: &str = "If the call fails \u{2014} including when the server's connection or session is lost \u{2014} the failure is reported and the action goes ahead";
/// The `onFailure=continue` chip's tooltip for command/http (page.tsx:404).
pub const ON_FAILURE_CONTINUE_TITLE: &str = "Set explicitly to fail-open: if this hook fails, the failure is reported and the action goes ahead (also what happens when it's unset)";

/// A truthy `key` on an object handler (`"key" in h && h.key`).
fn flag(h: &Value, key: &str) -> bool {
    h.get(key).is_some_and(js::truthy)
}

/// A saved handler's line on `event`'s row (page.tsx:288-365), its pieces
/// in the TS's order. A handler that isn't an object (a hand-edited file;
/// the TS throws on its `in` checks) shows its `[]` only.
pub fn handler_pieces(event: &str, h: &Value) -> Vec<Piece> {
    let t = h.get("type");
    let mut out = vec![Piece::new(PieceKind::Type, format!("[{}]", react_text(t)))];
    if !h.is_object() {
        return out;
    }
    let t = t.and_then(Value::as_str).unwrap_or_default();
    let legacy = is_legacy_agent_hook(h);
    let prompt = || {
        slice16(
            h.get("prompt").and_then(Value::as_str).unwrap_or_default(),
            80,
        )
    };
    match t {
        "command" => out.push(Piece::new(PieceKind::Text, react_text(h.get("command")))),
        "http" => {
            let method = match h.get("method") {
                None | Some(Value::Null) => "POST".to_owned(),
                m => react_text(m),
            };
            out.push(Piece::new(
                PieceKind::Text,
                format!(
                    "{method} {}",
                    claudius_core::plugins::url_without_credentials(&react_text(h.get("url")))
                ),
            ));
        }
        "prompt" => out.push(Piece::new(PieceKind::Text, prompt())),
        "agent" if !legacy => out.push(Piece::new(PieceKind::Text, prompt())),
        _ => {}
    }
    if legacy {
        if let Some(name) = legacy_agent_hook_name(h) {
            out.push(Piece::new(PieceKind::Text, name));
        }
        out.push(
            Piece::new(PieceKind::Warn, "won't run \u{2014} no prompt")
                .title(LEGACY_AGENT_TITLE)
                .test_id("hook-agent-legacy"),
        );
    }
    if matches!(t, "agent" | "prompt")
        && let Some(Value::String(model)) = h.get("model")
        && !model.is_empty()
    {
        out.push(
            Piece::new(PieceKind::Muted, format!("model={model}")).test_id("hook-model-badge"),
        );
    }
    if matches!(t, "agent" | "prompt")
        && !legacy
        && !HandlerType::parse(t).is_some_and(|ht| handler_type_allowed(ht, event))
    {
        out.push(
            Piece::new(PieceKind::Warn, format!("won't run on {event}"))
                .title(handler_disallowed_title(t))
                .test_id("hook-handler-disallowed"),
        );
    }
    if t == "mcp_tool" {
        let text = match h.get("server") {
            Some(Value::String(server)) => {
                format!("{server} \u{b7} {}", react_text(h.get("tool")))
            }
            _ => react_text(h.get("tool")),
        };
        out.push(Piece::new(PieceKind::Text, text));
    }
    if is_legacy_mcp_tool_hook(h) {
        let no_server = !matches!(h.get("server"), Some(Value::String(_)));
        let (text, title) = if no_server {
            ("won't run \u{2014} no server", LEGACY_MCP_NO_SERVER_TITLE)
        } else {
            ("arguments ignored", LEGACY_MCP_ARGUMENTS_TITLE)
        };
        out.push(
            Piece::new(PieceKind::Warn, text)
                .title(title)
                .test_id("hook-mcp-tool-legacy"),
        );
    }
    if let Some(timeout) = h.get("timeout").filter(|v| !v.is_null()) {
        out.push(Piece::new(
            PieceKind::Muted,
            format!("timeout={}s", react_text(Some(timeout))),
        ));
    }
    if flag(h, "async") {
        out.push(Piece::new(PieceKind::Muted, "async"));
    }
    if flag(h, "once") {
        out.push(Piece::new(PieceKind::Muted, "once"));
    }
    if handler_blocks_on_failure(h) {
        let ignored = on_failure_block_ignored_reason(
            t,
            Some(event),
            true,
            flag(h, "async"),
            flag(h, "asyncRewake"),
        );
        out.push(match ignored {
            Some(OnFailureIgnored::Event) => Piece::new(
                PieceKind::Warn,
                format!("onFailure ignored on {event}"),
            )
            .title(format!(
                "Claude Code ignores onFailure: \"block\" on {event} \u{2014} a failure here never blocks"
            ))
            .test_id("hook-onfailure-ignored"),
            Some(r) => Piece::new(PieceKind::Warn, format!("onFailure ignored ({})", r.as_str()))
                .title(ON_FAILURE_ASYNC_TITLE)
                .test_id("hook-onfailure-ignored"),
            None => Piece::new(PieceKind::Muted, "onFailure=block")
                .title(if t == "mcp_tool" {
                    ON_FAILURE_MCP_TOOL_TITLE
                } else {
                    ON_FAILURE_TITLE
                })
                .test_id("hook-onfailure-badge"),
        });
    }
    // CC 2.1.353: the explicit fail-open chip (page.tsx:396-410).
    if handler_continues_on_failure(h) {
        out.push(
            Piece::new(PieceKind::Muted, "onFailure=continue")
                .title(if t == "mcp_tool" {
                    ON_FAILURE_CONTINUE_MCP_TOOL_TITLE
                } else {
                    ON_FAILURE_CONTINUE_TITLE
                })
                .test_id("hook-onfailure-continue-badge"),
        );
    }
    if flag(h, "continueOnBlock") {
        out.push(Piece::new(PieceKind::Muted, "continueOnBlock"));
    }
    if flag(h, "if") {
        out.push(Piece::new(
            PieceKind::Muted,
            format!("if={}", react_text(h.get("if"))),
        ));
        if !claudius_core::hooks::if_allowed(event) {
            out.push(
                Piece::new(PieceKind::Warn, "never runs")
                    .title(format!(
                        "Claude Code doesn't run a hook with an \"if\" on {event}. Remove it and add it again without one."
                    ))
                    .test_id("hook-if-never-runs"),
            );
        }
    }
    out
}

/// The remove `confirm()` (page.tsx:278), and which hook it is: its matcher
/// and what it runs, as its row shows them.
pub fn remove_message(event: &str, group: Option<&Value>) -> String {
    let mut text = format!("Remove this hook for {event}?");
    let Some(group) = group else {
        return text;
    };
    text.push_str(&format!("\n\nMatcher: {}", matcher_text(group)));
    for h in group_handlers(group) {
        let line: Vec<String> = handler_pieces(event, h)
            .into_iter()
            .filter(|p| matches!(p.kind, PieceKind::Type | PieceKind::Text))
            .map(|p| p.text)
            .collect();
        text.push('\n');
        text.push_str(&line.join(" "));
    }
    text
}

/// "No hooks match “…”." (page.tsx:216), with the query as typed.
pub fn no_match_message(query: &str) -> String {
    format!("No hooks match \u{201c}{query}\u{201d}.")
}
