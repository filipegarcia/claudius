//! `Options` → CLI argv / env / initialize payload.
//!
//! This mirrors `ProcessTransport.initialize()` in
//! `@anthropic-ai/claude-agent-sdk/sdk.mjs` (v0.3.352) flag-for-flag and in
//! the same order, so a Rust-spawned `claude` sees exactly the argv the TS
//! SDK would have produced for the same options. When bumping the SDK, diff
//! the arg builder there against [`Options::to_args`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::error::AgentError;
use crate::hooks::HookMatcher;
use crate::mcp::SdkMcpServer;
use crate::permission::{CanUseTool, OnElicitation};

/// SDK version whose wire behaviour this crate mirrors ([`crate::SDK_VERSION`]).
/// Exported to the CLI as `CLAUDE_AGENT_SDK_VERSION`, same as the TS SDK does
/// on import.
pub const MIRRORED_SDK_VERSION: &str = crate::SDK_VERSION;

#[derive(Clone, Debug)]
pub enum ThinkingConfig {
    Adaptive {
        display: Option<String>,
    },
    Enabled {
        budget_tokens: Option<u64>,
        display: Option<String>,
    },
    Disabled,
}

#[derive(Clone, Debug)]
pub enum SystemPrompt {
    /// Fully custom prompt (replaces Claude Code's).
    Custom {
        prompt: String,
        snapshot: Option<bool>,
    },
    /// Pre-split custom prompt parts.
    Parts(Vec<String>),
    /// Claude Code's own prompt, optionally with an append.
    Preset {
        append: Option<String>,
        exclude_dynamic_sections: Option<bool>,
        snapshot: Option<bool>,
    },
}

#[derive(Clone, Debug)]
pub enum Tools {
    List(Vec<String>),
    /// `--tools=default`
    Default,
}

#[derive(Clone, Debug)]
pub struct LocalPlugin {
    pub path: PathBuf,
    pub skip_mcp_discovery: bool,
}

/// How a launch value reaches the CLI: on its command line (`"argv"`), or in
/// the `initialize` request over stdin (`"initialize"`), which the CLI then
/// reads before it starts (`--await-initialize`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Argv,
    Initialize,
}

/// MCP server entry. `External` servers go to `--mcp-config`; `Sdk` servers
/// are hosted in this process and reached via `mcp_message` control requests.
#[derive(Clone)]
pub enum McpServerConfig {
    External(Value),
    Sdk(Arc<dyn SdkMcpServer>),
}

impl std::fmt::Debug for McpServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            McpServerConfig::External(v) => f.debug_tuple("External").field(v).finish(),
            McpServerConfig::Sdk(_) => f.write_str("Sdk(..)"),
        }
    }
}

/// Options accepted by [`crate::Query::spawn`]. Field names follow the TS
/// `Options` type (camelCase there, snake_case here).
/// `stderr` callback: each chunk of the CLI's stderr as it arrives, decoded
/// as UTF-8 (a code point split across reads is held back for the next
/// chunk), like the SDK's `options.stderr`. Chunks aren't lines.
pub type StderrFn = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone, Default)]
pub struct Options {
    pub cwd: Option<PathBuf>,
    /// Path to the `claude` executable. Defaults to [`crate::binary::locate`]
    /// (so does an empty path, as the SDK's `if (!path)`). Leaving it unset
    /// also makes a resumed / continued session pass `--await-initialize`
    /// (SDK 0.3.327, [`Self::to_args`]).
    pub path_to_claude_code_executable: Option<PathBuf>,
    /// The interpreter for a JS/TS entry point (`executable`): a
    /// `path_to_claude_code_executable` ending in `.js`, `.mjs`, `.ts`,
    /// `.tsx` or `.jsx` runs as `<executable> <executable_args…> <path>`.
    /// Defaults to `node`.
    pub executable: Option<String>,
    /// `executableArgs`: put before the CLI arguments, for a native binary
    /// too, exactly like the SDK.
    pub executable_args: Vec<String>,
    /// Full environment for the child. `None` inherits this process's env
    /// (the TS default is `{ ...process.env }`; a provided env REPLACES it).
    pub env: Option<HashMap<String, String>>,

    pub model: Option<String>,
    pub fallback_model: Option<String>,
    pub agent: Option<String>,
    pub permission_mode: Option<String>,
    pub allow_dangerously_skip_permissions: bool,
    pub permission_prompt_tool_name: Option<String>,
    pub permission_prompts: Option<String>,
    pub effort: Option<String>,
    pub thinking: Option<ThinkingConfig>,
    /// JS numbers, printed the way the SDK's template literal prints them
    /// (`2.5`, `1e+21`). `--max-turns` only for a truthy value (not 0 / NaN).
    pub max_turns: Option<f64>,
    pub max_budget_usd: Option<f64>,
    /// `taskBudget.total`: printed whenever a `taskBudget` is set.
    pub task_budget_total: Option<f64>,
    pub betas: Vec<String>,
    pub json_schema: Option<Value>,
    pub debug: bool,
    pub debug_file: Option<PathBuf>,

    pub continue_conversation: bool,
    pub resume: Option<String>,
    pub session_id: Option<String>,
    pub resume_session_at: Option<String>,
    /// SDK 0.3.312 types this as a string (passed through verbatim).
    pub resume_drops_turn: Option<String>,
    pub fork_session: bool,
    /// `Some(false)` → `--no-session-persistence`.
    pub persist_session: Option<bool>,

    pub channels: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    pub tools: Option<Tools>,
    /// `None` = "all" (Skill unrestricted), `Some(list)` = `Skill(name)` rules.
    pub skills: Option<SkillsOption>,
    /// Insertion-ordered like the TS object: `--mcp-config` (or the
    /// `initialize` request's `mcpServers`) and `sdkMcpServers` list servers
    /// in the order they were added.
    pub mcp_servers: IndexMap<String, McpServerConfig>,
    /// `mcpServersDelivery`: where the external `mcp_servers` go. `None` is
    /// the SDK's default, [`Delivery::Initialize`] since 0.3.333: the
    /// `initialize` request's `mcpServers`, with `--await-initialize` and no
    /// `--mcp-config`, so their `env` / `headers` stay off the command line.
    /// A `--sdk-url` session keeps them on argv (it can't read that request
    /// at launch). In-process (`Sdk`) servers are never affected.
    pub mcp_servers_delivery: Option<Delivery>,
    pub strict_mcp_config: bool,
    pub setting_sources: Option<Vec<String>>,
    pub additional_directories: Vec<PathBuf>,
    pub project_config_root: Option<PathBuf>,
    pub plugins: Vec<LocalPlugin>,
    pub include_partial_messages: bool,
    pub include_hook_events: bool,
    pub session_mirror: bool,
    /// `verbatimPrompts`: every user message goes out with
    /// `client_composed: true`, so the CLI takes the text as written (no
    /// `@path` expansion, no slash-command dispatch, no turn-start
    /// attachments). Host-side only: it changes no argv, env or
    /// `initialize` field.
    pub verbatim_prompts: bool,
    /// JSON string (or path) handed to `--settings`.
    pub settings: Option<String>,
    pub managed_settings: Option<String>,
    /// Sandbox settings, folded into `--settings` by [`crate::sandbox::merge_into_args`] (the SDK's `CZ()`).
    pub sandbox: Option<Value>,
    /// Raw `--flag value` pairs; `None` value → bare `--flag`.
    /// Insertion-ordered (emitted in order, `settings` last unless already present).
    pub extra_args: IndexMap<String, Option<String>>,
    /// `enableFileCheckpointing` → `CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=true`.
    pub enable_file_checkpointing: bool,
    /// `toolConfig` (e.g. `{askUserQuestion:{previewFormat:"html"}}`) — the
    /// SDK translates it to `CLAUDE_CODE_QUESTION_*` env vars.
    pub tool_config: Option<Value>,

    // ---- initialize-request config (sent over the control channel) ----
    pub system_prompt: Option<SystemPrompt>,
    pub plan_mode_instructions: Option<String>,
    pub append_subagent_system_prompt: Option<String>,
    pub agents: Option<Value>,
    pub title: Option<String>,
    pub prompt_suggestions: Option<bool>,
    pub agent_progress_summaries: Option<bool>,
    pub forward_subagent_text: Option<bool>,
    pub per_task_stop_affordance: Option<bool>,
    /// `askWhenAutoModeCannotCheck` (SDK 0.3.339): where auto mode's safety
    /// check can't run, the CLI asks `can_use_tool` (with
    /// `auto_mode_unchecked`) instead of refusing the call.
    pub ask_when_auto_mode_cannot_check: Option<bool>,
    /// Any other initialize fields, merged verbatim after the modelled ones
    /// (forward-compat escape hatch). SDK 0.3.352 initialize fields Claudius
    /// never sets, so they aren't typed here: `toolAliases`,
    /// `codeRunningMcpTools`, `webSearchIsolationExemptMcpServers`,
    /// `supportedDialogKinds` (needs an `onUserDialog` callback),
    /// `rapidFollowupPreempt`, `forwardNestedSubagentToolCalls`, the
    /// internal `offersBypassSwitchBack` / `keepsBypassHeld` /
    /// `allowedControlRequests` (only `query()`'s internal callers pass
    /// them), `agentSdkVersion` (only under a `claude-desktop*`
    /// entrypoint), `workspaceTrust`, `plugins` under `pluginDelivery:
    /// "initialize"` (or a plugin's `requiredByOrganization`), and
    /// `managedSettings` / `settings` / `disallowedTools` /
    /// `additionalDirectories` under their `*Delivery: "initialize"` options
    /// (Claudius leaves those at their default, argv). `mcpServers` is
    /// [`Self::mcp_servers_delivery`]'s.
    pub initialize_extra: Map<String, Value>,

    // ---- callbacks ----
    pub can_use_tool: Option<Arc<dyn CanUseTool>>,
    pub on_elicitation: Option<Arc<dyn OnElicitation>>,
    /// Insertion-ordered: callback ids (`hook_<n>`) are assigned in this
    /// order, exactly like the TS SDK walking the `hooks` object.
    pub hooks: IndexMap<String, Vec<HookMatcher>>,
    pub stderr: Option<StderrFn>,
}

#[derive(Clone, Debug)]
pub enum SkillsOption {
    All,
    Named(Vec<String>),
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("cwd", &self.cwd)
            .field("model", &self.model)
            .field("permission_mode", &self.permission_mode)
            .field("resume", &self.resume)
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

fn eq(flag: &str, value: impl std::fmt::Display) -> String {
    format!("{flag}={value}")
}

/// A JS number in a template literal (`${n}`).
fn js_number(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else {
        crate::js::number_to_string(n)
    }
}

/// The SDK tests its string options for truthiness (`if (model)`), so an
/// empty string is the same as none.
fn truthy(s: &Option<String>) -> Option<&String> {
    s.as_ref().filter(|s| !s.is_empty())
}

/// `T_()` — `[flag, value]`, except values that look like flags are glued
/// with `=` so the CLI's parser can't mistake them for a new option.
fn flag_value(flag: &str, value: &str) -> Vec<String> {
    if value.len() > 1 && value.starts_with('-') {
        vec![eq(flag, value)]
    } else {
        vec![flag.to_string(), value.to_string()]
    }
}

/// `TVe()` — skill names go verbatim into `Skill(<name>)`; the TS SDK only
/// validates them (non-empty), it does not escape.
fn validate_skill(name: &str) -> Result<&str, AgentError> {
    if name.trim().is_empty() {
        return Err(AgentError::InvalidOptions(
            "Skill names must be non-empty strings.".into(),
        ));
    }
    Ok(name)
}

/// `ProcessTransport` (SDK 0.3.352): unless the env names a crash-reporting
/// choice (a non-empty `BUN_ENABLE_CRASH_REPORTING` or
/// `BUN_CRASH_REPORT_URL`), the CLI starts with
/// `BUN_ENABLE_CRASH_REPORTING=0`. The names match exactly, or in any case on
/// Windows, where an empty one in another case is replaced too.
fn bun_crash_reporting_off(env: &mut HashMap<String, String>, windows: bool) {
    const NAMES: [&str; 2] = ["BUN_ENABLE_CRASH_REPORTING", "BUN_CRASH_REPORT_URL"];
    let named: Vec<String> = env
        .keys()
        .filter(|k| {
            if windows {
                NAMES.contains(&k.to_uppercase().as_str())
            } else {
                NAMES.contains(&k.as_str())
            }
        })
        .cloned()
        .collect();
    if named.iter().any(|k| !env[k].is_empty()) {
        return;
    }
    for k in &named {
        if k.to_uppercase() == NAMES[0] {
            env.remove(k);
        }
    }
    env.insert(NAMES[0].into(), "0".into());
}

/// `ProcessTransport` (SDK 0.3.358, `sG`): on Linux, a non-empty
/// `LD_LIBRARY_PATH` loses its leading and trailing separators (`:`, `;`,
/// `\n`), and each run of two or more of them becomes one: the run's
/// character when it repeats one, else `:`. A value that changes is set to
/// the result, or to `/dev/null/none` when nothing is left. The SDK gates it
/// on a protection flag whose reader the bundle never installs, so it always
/// applies. `linux` is `process.platform === "linux"`.
pub fn tidy_ld_library_path(env: &mut HashMap<String, String>, linux: bool) {
    const KEY: &str = "LD_LIBRARY_PATH";
    if !linux {
        return;
    }
    let Some(value) = env.get(KEY).filter(|v| !v.is_empty()) else {
        return;
    };
    let sep = |c: char| matches!(c, ':' | ';' | '\n');
    let mut tidy = String::with_capacity(value.len());
    let mut chars = value.trim_matches(sep).chars().peekable();
    while let Some(c) = chars.next() {
        if !sep(c) {
            tidy.push(c);
            continue;
        }
        let mut mixed = false;
        while let Some(&next) = chars.peek().filter(|&&n| sep(n)) {
            mixed |= next != c;
            chars.next();
        }
        tidy.push(if mixed { ':' } else { c });
    }
    if tidy != *value {
        if tidy.is_empty() {
            tidy = "/dev/null/none".into();
        }
        env.insert(KEY.into(), tidy);
    }
}

/// Names in a Claudius server's environment that only the server reads, not
/// the programs it starts.
pub const SERVER_ONLY_ENV: [&str; 2] = ["CLAUDIUS_ACCESS_TOKEN", "CLAUDIUS_CHAT_ADMIN_TOKEN"];

/// This process's environment, as Node's `process.env` reads it: what isn't
/// UTF-8 in a name or a value becomes U+FFFD. (`std::env::vars` panics.)
/// Without [`SERVER_ONLY_ENV`], as it is for what this process starts.
pub fn process_env() -> HashMap<String, String> {
    let text = |s: std::ffi::OsString| s.to_string_lossy().into_owned();
    std::env::vars_os()
        .map(|(k, v)| (text(k), text(v)))
        .filter(|(k, _)| !SERVER_ONLY_ENV.contains(&k.as_str()))
        .collect()
}

impl Options {
    /// SDK-hosted MCP servers (split out of `mcp_servers`).
    pub fn sdk_mcp_servers(&self) -> IndexMap<String, Arc<dyn SdkMcpServer>> {
        self.mcp_servers
            .iter()
            .filter_map(|(k, v)| match v {
                McpServerConfig::Sdk(s) => Some((k.clone(), s.clone())),
                McpServerConfig::External(_) => None,
            })
            .collect()
    }

    fn external_mcp_servers(&self) -> Map<String, Value> {
        self.mcp_servers
            .iter()
            .filter_map(|(k, v)| match v {
                McpServerConfig::External(cfg) => Some((k.clone(), cfg.clone())),
                McpServerConfig::Sdk(_) => None,
            })
            .collect()
    }

    /// Whether the executable comes from the SDK's own lookup: no
    /// `pathToClaudeCodeExecutable`, or an empty one (`if (!path)`).
    pub(crate) fn uses_bundled_executable(&self) -> bool {
        self.path_to_claude_code_executable
            .as_ref()
            .is_none_or(|p| p.as_os_str().is_empty())
    }

    /// `--sdk-url` among `extraArgs` (a `sdk-url` key, or one starting
    /// `sdk-url=`) or `executableArgs` (`/^--sdk-url(=|$)/`): that session
    /// can't read the initialize request at launch (SDK 0.3.327).
    fn has_sdk_url(&self) -> bool {
        self.extra_args
            .keys()
            .any(|k| k == "sdk-url" || k.starts_with("sdk-url="))
            || self.executable_args.iter().any(|a| {
                a.strip_prefix("--sdk-url")
                    .is_some_and(|r| r.is_empty() || r.starts_with('='))
            })
    }

    /// SDK 0.3.327 `readsInitializeAtBoot`: a resumed or continued session
    /// on the bundled CLI (no `pathToClaudeCodeExecutable`, no
    /// `spawnClaudeCodeProcess`, no `--sdk-url`) launches with
    /// `--await-initialize`, so the CLI reads the `initialize` request before
    /// it loads the conversation. A plugin's `requiredByOrganization` arms
    /// it too, but [`LocalPlugin`] doesn't model that field (Claudius passes
    /// no plugins). Of the `*Delivery: "initialize"` triggers only
    /// [`Self::mcp_servers_via_initialize`] is modelled: Claudius keeps
    /// `pluginDelivery`, `managedSettingsDelivery`, `settingsDelivery`,
    /// `disallowedToolsDelivery` and `additionalDirectoriesDelivery` (SDK
    /// 0.3.352) at their default, argv.
    fn reads_initialize_at_boot(&self) -> bool {
        (truthy(&self.resume).is_some() || self.continue_conversation)
            && self.uses_bundled_executable()
            && !self.has_sdk_url()
    }

    /// The SDK's `mcpServersViaInitialize`: `mcpServersDelivery ===
    /// "initialize"` (its default since 0.3.333), at least one external
    /// server, and no `--sdk-url`.
    pub(crate) fn mcp_servers_via_initialize(&self) -> bool {
        self.mcp_servers_delivery.unwrap_or(Delivery::Initialize) == Delivery::Initialize
            && !self.external_mcp_servers().is_empty()
            && !self.has_sdk_url()
    }

    /// Build the CLI argv (without the executable).
    pub fn to_args(&self) -> Result<Vec<String>, AgentError> {
        let mut allowed = self.allowed_tools.clone();
        if let Some(skills) = &self.skills {
            let extra: Vec<String> = match skills {
                SkillsOption::All => vec!["Skill".into()],
                SkillsOption::Named(names) => names
                    .iter()
                    .map(|n| validate_skill(n).map(|n| format!("Skill({n})")))
                    .collect::<Result<_, _>>()?,
            };
            for e in extra {
                if !allowed.contains(&e) {
                    allowed.push(e);
                }
            }
        }

        let mut g: Vec<String> = [
            "--output-format",
            "stream-json",
            "--verbose",
            "--input-format",
            "stream-json",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        if let Some(t) = &self.thinking {
            match t {
                ThinkingConfig::Enabled {
                    budget_tokens: None,
                    ..
                } => g.push("--thinking=adaptive".into()),
                ThinkingConfig::Enabled {
                    budget_tokens: Some(n),
                    ..
                } => g.push(eq("--max-thinking-tokens", n)),
                ThinkingConfig::Disabled => g.push("--thinking=disabled".into()),
                ThinkingConfig::Adaptive { .. } => g.push("--thinking=adaptive".into()),
            }
            let display = match t {
                ThinkingConfig::Enabled { display, .. } | ThinkingConfig::Adaptive { display } => {
                    display.as_ref()
                }
                ThinkingConfig::Disabled => None,
            };
            if let Some(d) = display.filter(|d| !d.is_empty()) {
                g.push(eq("--thinking-display", d));
            }
        }
        if let Some(e) = truthy(&self.effort) {
            g.push(eq("--effort", e));
        }
        if let Some(n) = self.max_turns.filter(|n| *n != 0.0 && !n.is_nan()) {
            g.push(eq("--max-turns", js_number(n)));
        }
        if let Some(b) = self.max_budget_usd {
            g.push(eq("--max-budget-usd", js_number(b)));
        }
        if let Some(t) = self.task_budget_total {
            g.push(eq("--task-budget", js_number(t)));
        }
        let model = truthy(&self.model);
        if let Some(m) = model {
            g.push(eq("--model", m));
        }
        if let Some(a) = truthy(&self.agent) {
            g.push(eq("--agent", a));
        }
        if !self.betas.is_empty() {
            g.push(eq("--betas", self.betas.join(",")));
        }
        if let Some(s) = &self.json_schema {
            g.push(eq("--json-schema", crate::js::stringify(s)));
        }
        if let Some(f) = self
            .debug_file
            .as_ref()
            .filter(|f| !f.as_os_str().is_empty())
        {
            g.push(eq("--debug-file", f.display()));
        } else {
            if self.debug {
                g.push("--debug".into());
            }
            if let Some(f) = sdk_debug_file(|k| std::env::var(k).ok()) {
                // As the SDK, which shares the file (here the CLI makes it).
                g.push(eq("--debug-file", f));
            }
        }
        let prompt_tool = truthy(&self.permission_prompt_tool_name);
        if self.can_use_tool.is_some() {
            if prompt_tool.is_some() {
                return Err(AgentError::InvalidOptions(
                    "canUseTool callback cannot be used with permissionPromptToolName. Please use one or the other."
                        .into(),
                ));
            }
            g.push("--permission-prompt-tool=stdio".into());
        } else if let Some(name) = prompt_tool {
            g.push(eq("--permission-prompt-tool", name));
        }
        if let Some(p) = truthy(&self.permission_prompts) {
            g.push(eq("--permission-prompts", p));
        }
        if self.continue_conversation {
            g.push("--continue".into());
        }
        if let Some(r) = truthy(&self.resume) {
            g.push(eq("--resume", r));
        }
        for c in &self.channels {
            g.push(eq("--channels", c));
        }
        if !allowed.is_empty() {
            g.push(eq("--allowedTools", allowed.join(",")));
        }
        if !self.disallowed_tools.is_empty() {
            g.push(eq("--disallowedTools", self.disallowed_tools.join(",")));
        }
        match &self.tools {
            Some(Tools::List(list)) => g.push(eq("--tools", list.join(","))),
            Some(Tools::Default) => g.push("--tools=default".into()),
            None => {}
        }
        let external = self.external_mcp_servers();
        if !external.is_empty() && !self.mcp_servers_via_initialize() {
            let cfg = crate::js::stringify(&json!({ "mcpServers": external }));
            g.extend(flag_value("--mcp-config", &cfg));
        }
        if let Some(src) = &self.setting_sources {
            g.push(eq("--setting-sources", src.join(",")));
        }
        if self.strict_mcp_config {
            g.push("--strict-mcp-config".into());
        }
        if let Some(m) = truthy(&self.permission_mode) {
            g.push(eq("--permission-mode", m));
        }
        if self.allow_dangerously_skip_permissions {
            g.push("--allow-dangerously-skip-permissions".into());
        }
        if let Some(fb) = truthy(&self.fallback_model) {
            if model == Some(fb) {
                return Err(AgentError::InvalidOptions(
                    "Fallback model cannot be the same as the main model. Please specify a different model for fallbackModel option."
                        .into(),
                ));
            }
            g.push(eq("--fallback-model", fb));
        }
        if self.include_hook_events {
            g.push("--include-hook-events".into());
        }
        if self.include_partial_messages {
            g.push("--include-partial-messages".into());
        }
        if self.session_mirror {
            g.push("--session-mirror".into());
        }
        if let Some(root) = &self.project_config_root {
            g.push(eq("--project-config-root", root.display()));
        }
        for d in &self.additional_directories {
            g.push(eq("--add-dir", d.display()));
        }
        if self.mcp_servers_via_initialize() || self.reads_initialize_at_boot() {
            g.push("--await-initialize".into());
        }
        for p in &self.plugins {
            if p.skip_mcp_discovery {
                g.push(eq("--plugin-dir-no-mcp", p.path.display()));
            } else {
                g.push(eq("--plugin-dir", p.path.display()));
            }
        }
        if self.fork_session {
            g.push("--fork-session".into());
        }
        if let Some(at) = truthy(&self.resume_session_at) {
            g.push(eq("--resume-session-at", at));
        }
        if let Some(d) = &self.resume_drops_turn {
            g.push(eq("--resume-drops-turn", d));
        }
        if let Some(id) = truthy(&self.session_id) {
            g.push(eq("--session-id", id));
        }
        if self.persist_session == Some(false) {
            g.push("--no-session-persistence".into());
        }
        if let Some(ms) = truthy(&self.managed_settings) {
            g.extend(flag_value("--managed-settings", ms));
        }

        // `vt = {...extraArgs}; if (settings) vt.settings = settings;
        // CZ(vt, sandbox)`: an extraArgs `settings` keeps its position.
        let mut extra = self.extra_args.clone();
        if let Some(settings) = self.settings.as_ref().filter(|s| !s.is_empty()) {
            extra.insert("settings".into(), Some(settings.clone()));
        }
        if let Some(sandbox) = &self.sandbox {
            crate::sandbox::merge_into_args(&mut extra, sandbox)?;
        }
        for (k, v) in extra {
            match v {
                None => g.push(format!("--{k}")),
                Some(v) => g.extend(flag_value(&format!("--{k}"), &v)),
            }
        }
        Ok(g)
    }

    /// Child environment. Mirrors the TS transport: inherit (or use the
    /// provided env verbatim), tag the entrypoint, drop `NODE_OPTIONS`, only
    /// pass `DEBUG` through when `DEBUG_CLAUDE_AGENT_SDK` is set, tidy a
    /// Linux `LD_LIBRARY_PATH` ([`tidy_ld_library_path`]), and keep Bun's
    /// crash reporter off unless the env chose otherwise.
    pub fn to_env(&self) -> HashMap<String, String> {
        self.env_over(process_env)
    }

    /// [`Self::to_env`] with `inherited` standing in for the process env.
    fn env_over(
        &self,
        inherited: impl FnOnce() -> HashMap<String, String>,
    ) -> HashMap<String, String> {
        // --- query() (sdk.mjs) ---
        let custom_env = self.env.is_some();
        let mut env: HashMap<String, String> = self.env.clone().unwrap_or_else(inherited);
        let missing =
            |env: &HashMap<String, String>, k: &str| env.get(k).is_none_or(|v| v.is_empty());
        if missing(&env, "CLAUDE_CODE_ENTRYPOINT") {
            env.insert("CLAUDE_CODE_ENTRYPOINT".into(), "sdk-ts".into());
        }
        // `query()` writes its version into the host's own `process.env`
        // before copying it, so an inherited env always carries this SDK's
        // version; a custom `env` keeps a non-empty one.
        if !custom_env || missing(&env, "CLAUDE_AGENT_SDK_VERSION") {
            env.insert(
                "CLAUDE_AGENT_SDK_VERSION".into(),
                MIRRORED_SDK_VERSION.into(),
            );
        }
        if self.enable_file_checkpointing {
            env.insert(
                "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING".into(),
                "true".into(),
            );
        }
        if !env
            .keys()
            .any(|k| k.eq_ignore_ascii_case("CLAUDE_CODE_SDK_READS_SESSION_STATE"))
        {
            env.insert("CLAUDE_CODE_SDK_READS_SESSION_STATE".into(), "1".into());
        }
        let ask = self
            .tool_config
            .as_ref()
            .and_then(|t| t.get("askUserQuestion"));
        if let Some(fmt) = ask
            .and_then(|a| a.get("previewFormat"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            env.insert("CLAUDE_CODE_QUESTION_PREVIEW_FORMAT".into(), fmt.into());
        }
        let truthy = |v: Option<&Value>| match v {
            None | Some(Value::Null) | Some(Value::Bool(false)) => false,
            Some(Value::String(s)) => !s.is_empty(),
            Some(Value::Number(n)) => n.as_f64() != Some(0.0),
            _ => true,
        };
        for (on, key) in [
            (
                truthy(ask.and_then(|a| a.get("extendedQuestions"))),
                "CLAUDE_CODE_QUESTION_EXTENDED",
            ),
            (
                truthy(ask.and_then(|a| a.get("optionalDescriptions"))),
                "CLAUDE_CODE_QUESTION_OPTIONAL_DESCRIPTIONS",
            ),
            (false, "CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES"),
        ] {
            if on {
                env.insert(key.into(), "1".into());
            } else if !custom_env {
                env.retain(|k, _| !k.eq_ignore_ascii_case(key));
            }
        }
        // --- ProcessTransport ---
        env.remove("NODE_OPTIONS");
        let debug_sdk = env.get("DEBUG_CLAUDE_AGENT_SDK").is_some_and(|v| is_on(v));
        if debug_sdk {
            env.insert("DEBUG".into(), "1".into());
        } else {
            env.remove("DEBUG");
        }
        tidy_ld_library_path(&mut env, cfg!(target_os = "linux"));
        bun_crash_reporting_off(&mut env, cfg!(windows));
        env
    }

    /// The `initialize` control request body (`buildInitializeRequest`).
    /// `hooks` carries the callback ids the query assigned; `manifests` is
    /// the result of [`crate::mcp::capture_manifests`].
    pub(crate) fn initialize_request(
        &self,
        hooks: Option<Value>,
        manifests: Option<Map<String, Value>>,
    ) -> Value {
        let mut req = Map::new();
        req.insert("subtype".into(), "initialize".into());
        if let Some(h) = hooks {
            req.insert("hooks".into(), h);
        }
        let sdk = self.sdk_mcp_servers();
        if !sdk.is_empty() {
            let names: Vec<&String> = sdk.keys().collect();
            req.insert("sdkMcpServers".into(), json!(names));
        }
        // `{name: settings}` for servers with non-empty settings only.
        let configs: Map<String, Value> = sdk
            .iter()
            .filter_map(|(name, server)| {
                let s = server.settings().to_json();
                (!s.is_empty()).then(|| (name.clone(), Value::Object(s)))
            })
            .collect();
        if !configs.is_empty() {
            req.insert("sdkMcpServerConfigs".into(), Value::Object(configs));
        }
        if let Some(m) = manifests {
            req.insert("sdkMcpServerManifests".into(), Value::Object(m));
        }
        if let Some(s) = &self.json_schema {
            req.insert("jsonSchema".into(), s.clone());
        }
        // `query()` maps an unset systemPrompt to "" (an EMPTY custom prompt),
        // not to the Claude Code preset. Keep that exact behaviour.
        let (system_prompt, append, exclude, snapshot): (
            Option<Value>,
            Option<&String>,
            Option<bool>,
            Option<bool>,
        ) = match &self.system_prompt {
            None => (Some(json!([""])), None, None, None),
            Some(SystemPrompt::Custom { prompt, snapshot }) => {
                (Some(json!([prompt])), None, None, *snapshot)
            }
            Some(SystemPrompt::Parts(parts)) => (Some(json!(parts)), None, None, None),
            Some(SystemPrompt::Preset {
                append,
                exclude_dynamic_sections,
                snapshot,
            }) => (None, append.as_ref(), *exclude_dynamic_sections, *snapshot),
        };
        if let Some(sp) = system_prompt {
            req.insert("systemPrompt".into(), sp);
        }
        if let Some(a) = append {
            req.insert("appendSystemPrompt".into(), json!(a));
        }
        if let Some(p) = &self.plan_mode_instructions {
            req.insert("planModeInstructions".into(), json!(p));
        }
        if let Some(s) = snapshot {
            req.insert("systemPromptSnapshot".into(), json!(s));
        }
        if let Some(a) = &self.append_subagent_system_prompt {
            req.insert("appendSubagentSystemPrompt".into(), json!(a));
        }
        if let Some(e) = exclude {
            req.insert("excludeDynamicSections".into(), json!(e));
        }
        if let Some(a) = &self.agents {
            req.insert("agents".into(), a.clone());
        }
        if let Some(t) = &self.title {
            req.insert("title".into(), json!(t));
        }
        if let Some(SkillsOption::Named(names)) = &self.skills {
            req.insert("skills".into(), json!(names));
        }
        for (key, val) in [
            ("promptSuggestions", self.prompt_suggestions),
            ("agentProgressSummaries", self.agent_progress_summaries),
            ("forwardSubagentText", self.forward_subagent_text),
            ("perTaskStopAffordance", self.per_task_stop_affordance),
            (
                "askWhenAutoModeCannotCheck",
                self.ask_when_auto_mode_cannot_check,
            ),
        ] {
            if let Some(v) = val {
                req.insert(key.into(), json!(v));
            }
        }
        for (k, v) in &self.initialize_extra {
            req.insert(k.clone(), v.clone());
        }
        // The request's last field.
        if self.mcp_servers_via_initialize() {
            req.insert(
                "mcpServers".into(),
                Value::Object(self.external_mcp_servers()),
            );
        }
        Value::Object(req)
    }
}

/// The SDK's `xe`: how it reads a switch in the environment.
fn is_on(v: &str) -> bool {
    matches!(
        crate::js::trim(&v.to_lowercase()),
        "1" | "true" | "yes" | "on"
    )
}

/// The process's SDK debug log, when `DEBUG_CLAUDE_AGENT_SDK` is on.
fn sdk_debug_file(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    static STEM: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| format!("sdk-{}.txt", uuid::Uuid::new_v4()));
    if !env("DEBUG_CLAUDE_AGENT_SDK").is_some_and(|v| is_on(&v)) {
        return None;
    }
    let config = env("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty());
    let config = config.or_else(|| Some(format!("{}/.claude", env("HOME")?)))?;
    Some(crate::node_path::join(&[&config, "debug", &STEM]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GF94.
    #[test]
    fn the_sdk_debug_switch_reads_as_in_the_sdk() {
        let on = |v: &str| {
            let env = HashMap::from([
                ("DEBUG_CLAUDE_AGENT_SDK".to_owned(), v.to_owned()),
                ("DEBUG".to_owned(), "mine".to_owned()),
            ]);
            let o = Options {
                env: Some(env),
                ..Options::default()
            };
            o.to_env().get("DEBUG").cloned()
        };
        for v in ["1", "true", "YES", " on "] {
            assert_eq!(on(v).as_deref(), Some("1"), "{v}");
        }
        for v in ["", "0", "false", "no", "off", "2"] {
            assert_eq!(on(v), None, "{v}");
        }
        let file = |v: &'static str| {
            sdk_debug_file(move |k| match k {
                "DEBUG_CLAUDE_AGENT_SDK" => Some(v.into()),
                "HOME" => Some("/h".into()),
                _ => None,
            })
        };
        assert_eq!(file("off"), None);
        let on = file("on").unwrap();
        assert!(on.starts_with("/h/.claude/debug/sdk-"), "{on}");
        assert_eq!(file("1").unwrap(), on);
    }

    /// `query()` sets `process.env.CLAUDE_AGENT_SDK_VERSION` before copying
    /// the process env, so a parent's value never reaches the CLI; a custom
    /// `env` keeps its own non-empty value.
    #[test]
    fn sdk_version_env_overrides_inherited_value() {
        let parent =
            || HashMap::from([("CLAUDE_AGENT_SDK_VERSION".to_owned(), "9.9.9".to_owned())]);
        let version = |o: &Options| o.env_over(parent)["CLAUDE_AGENT_SDK_VERSION"].clone();
        assert_eq!(version(&Options::default()), crate::SDK_VERSION);
        let custom = |v: &str| Options {
            env: Some(HashMap::from([(
                "CLAUDE_AGENT_SDK_VERSION".to_owned(),
                v.to_owned(),
            )])),
            ..Options::default()
        };
        assert_eq!(version(&custom("1.2.3")), "1.2.3");
        assert_eq!(version(&custom("")), crate::SDK_VERSION);
        assert_eq!(
            version(&Options {
                env: Some(HashMap::new()),
                ..Options::default()
            }),
            crate::SDK_VERSION
        );
    }

    #[test]
    fn base_args_match_ts_sdk_prefix() {
        let o = Options::default();
        assert_eq!(
            o.to_args().unwrap(),
            vec![
                "--output-format",
                "stream-json",
                "--verbose",
                "--input-format",
                "stream-json"
            ]
        );
    }

    #[test]
    fn ordering_and_eq_style_flags() {
        let o = Options {
            model: Some("claude-opus-4-5".into()),
            permission_mode: Some("auto".into()),
            max_turns: Some(5.0),
            include_partial_messages: true,
            include_hook_events: true,
            session_id: Some("abc".into()),
            additional_directories: vec![PathBuf::from("/x")],
            ..Default::default()
        };
        let a = o.to_args().unwrap();
        let tail: Vec<&str> = a[5..].iter().map(String::as_str).collect();
        assert_eq!(
            tail,
            vec![
                "--max-turns=5",
                "--model=claude-opus-4-5",
                "--permission-mode=auto",
                "--include-hook-events",
                "--include-partial-messages",
                "--add-dir=/x",
                "--session-id=abc",
            ]
        );
    }

    #[test]
    fn mcp_config_excludes_sdk_servers() {
        struct Nop;
        #[async_trait::async_trait]
        impl SdkMcpServer for Nop {
            async fn handle(&self, _m: Value) -> Option<Value> {
                None
            }
        }
        let mut o = Options {
            mcp_servers_delivery: Some(Delivery::Argv),
            ..Options::default()
        };
        o.mcp_servers.insert(
            "ext".into(),
            McpServerConfig::External(json!({"command": "x"})),
        );
        o.mcp_servers
            .insert("inproc".into(), McpServerConfig::Sdk(Arc::new(Nop)));
        let a = o.to_args().unwrap();
        let i = a.iter().position(|s| s == "--mcp-config").unwrap();
        assert_eq!(a[i + 1], r#"{"mcpServers":{"ext":{"command":"x"}}}"#);
        let init = o.initialize_request(None, None);
        assert_eq!(init["sdkMcpServers"], json!(["inproc"]));
    }

    #[test]
    fn unset_system_prompt_is_empty_custom_prompt() {
        let init = Options::default().initialize_request(None, None);
        assert_eq!(init["systemPrompt"], json!([""]));
        let preset = Options {
            system_prompt: Some(SystemPrompt::Preset {
                append: Some("extra".into()),
                exclude_dynamic_sections: None,
                snapshot: Some(false),
            }),
            ..Default::default()
        }
        .initialize_request(None, None);
        assert!(preset.get("systemPrompt").is_none());
        assert_eq!(preset["appendSystemPrompt"], json!("extra"));
        assert_eq!(preset["systemPromptSnapshot"], json!(false));
    }

    #[test]
    fn fallback_equal_to_model_is_rejected() {
        let o = Options {
            model: Some("m".into()),
            fallback_model: Some("m".into()),
            ..Default::default()
        };
        assert!(o.to_args().is_err());
    }

    /// The SDK's `if (model)`-style tests: an empty string option is no
    /// flag, and an empty model can't clash with an empty fallback.
    #[test]
    fn empty_string_options_are_skipped_like_the_sdk() {
        let s = |v: &str| Some(v.to_owned());
        let o = Options {
            model: s(""),
            fallback_model: s(""),
            agent: s(""),
            effort: s(""),
            permission_mode: s(""),
            permission_prompts: s(""),
            permission_prompt_tool_name: s(""),
            resume: s(""),
            resume_session_at: s(""),
            session_id: s(""),
            managed_settings: s(""),
            debug_file: Some(PathBuf::new()),
            thinking: Some(ThinkingConfig::Adaptive { display: s("") }),
            ..Default::default()
        };
        assert_eq!(o.to_args().unwrap()[5..], ["--thinking=adaptive"]);
        // `canUseTool` with an empty `permissionPromptToolName` is no clash.
        struct Allow;
        #[async_trait::async_trait]
        impl CanUseTool for Allow {
            async fn can_use_tool(
                &self,
                _: &str,
                _: Value,
                _: crate::permission::ToolPermissionContext,
            ) -> Option<crate::permission::PermissionResult> {
                None
            }
        }
        let o = Options {
            can_use_tool: Some(Arc::new(Allow)),
            permission_prompt_tool_name: s(""),
            ..Default::default()
        };
        assert_eq!(
            o.to_args().unwrap()[5..],
            ["--permission-prompt-tool=stdio"]
        );
        // An empty model doesn't make an equal fallback a clash either.
        let o = Options {
            model: s(""),
            fallback_model: s("m"),
            ..Default::default()
        };
        assert_eq!(o.to_args().unwrap()[5..], ["--fallback-model=m"]);
    }

    /// `${n}`: JS number text, and `--max-turns` only for a truthy count.
    #[test]
    fn numbers_print_like_js_template_literals() {
        let tail = |max_turns, budget, task| {
            Options {
                max_turns,
                max_budget_usd: budget,
                task_budget_total: task,
                ..Default::default()
            }
            .to_args()
            .unwrap()[5..]
                .to_vec()
        };
        assert_eq!(
            tail(Some(2.5), Some(1e21), Some(1.5)),
            [
                "--max-turns=2.5",
                "--max-budget-usd=1e+21",
                "--task-budget=1.5"
            ]
        );
        assert_eq!(
            tail(Some(1e10), Some(0.000001), Some(3.0)),
            [
                "--max-turns=10000000000",
                "--max-budget-usd=0.000001",
                "--task-budget=3"
            ]
        );
        assert_eq!(
            tail(Some(-1.0), Some(1e-7), Some(0.0)),
            ["--max-turns=-1", "--max-budget-usd=1e-7", "--task-budget=0"]
        );
        assert_eq!(
            tail(Some(0.0), Some(f64::INFINITY), Some(f64::NAN)),
            ["--max-budget-usd=Infinity", "--task-budget=NaN"]
        );
        assert_eq!(
            tail(Some(f64::NAN), Some(-0.0), None),
            ["--max-budget-usd=0"]
        );
    }

    /// `to_args` feeds `{...extraArgs, settings?}` through the SDK's `CZ()`
    /// (the merge rules themselves are covered by `tests/sandbox_merge.rs`).
    #[test]
    fn sandbox_merges_into_settings() {
        let tail = |o: Options| o.to_args().map(|a| a[5..].to_vec());
        // No sandbox: settings go out verbatim, not re-serialized.
        assert_eq!(
            tail(Options {
                settings: Some(r#"{"a": 1.0}"#.into()),
                ..Default::default()
            })
            .unwrap(),
            ["--settings", r#"{"a": 1.0}"#]
        );
        // Sandbox: merged, normalized like JSON.stringify, and an enabled
        // sandbox defaults to failIfUnavailable.
        assert_eq!(
            tail(Options {
                settings: Some(r#"{"includeCoAuthoredBy":false,"n":1.0}"#.into()),
                sandbox: Some(json!({"enabled": true})),
                ..Default::default()
            })
            .unwrap(),
            [
                "--settings",
                r#"{"includeCoAuthoredBy":false,"n":1,"sandbox":{"enabled":true,"failIfUnavailable":true}}"#
            ]
        );
        // `settings` overrides an extraArgs `settings` in place; an empty
        // string is falsy, so the extraArgs one is the merge base.
        let mut extra = IndexMap::new();
        extra.insert("foo".to_string(), Some("1".to_string()));
        extra.insert("settings".to_string(), Some(r#"{"x":1}"#.to_string()));
        extra.insert("bare".to_string(), None);
        for (settings, base) in [(Some(r#"{"y":2}"#), r#""y":2"#), (Some(""), r#""x":1"#)] {
            assert_eq!(
                tail(Options {
                    settings: settings.map(Into::into),
                    extra_args: extra.clone(),
                    sandbox: Some(json!({})),
                    ..Default::default()
                })
                .unwrap(),
                [
                    "--foo".to_string(),
                    "1".into(),
                    "--settings".into(),
                    format!(r#"{{{base},"sandbox":{{}}}}"#),
                    "--bare".into()
                ]
            );
        }
        // A settings file path can't take a sandbox.
        let err = tail(Options {
            settings: Some("/etc/claude/settings.json".into()),
            sandbox: Some(json!({"enabled": true})),
            ..Default::default()
        })
        .unwrap_err();
        assert!(
            err.to_string()
                .contains(crate::sandbox::SETTINGS_PATH_CONFLICT),
            "{err}"
        );
        // A falsy sandbox is ignored, like `if (!t) return`.
        assert_eq!(
            tail(Options {
                sandbox: Some(json!(false)),
                ..Default::default()
            })
            .unwrap(),
            Vec::<String>::new()
        );
    }

    /// SDK 0.3.327 `readsInitializeAtBoot`: `Boolean(resume || continue) &&
    /// !pathToClaudeCodeExecutable && !spawnClaudeCodeProcess && !sdkUrl`.
    /// The golden wire fixtures pin the flag's place in the argv.
    #[test]
    fn await_initialize_only_for_a_bundled_resume_without_sdk_url() {
        let awaits = |o: Options| {
            o.to_args()
                .unwrap()
                .iter()
                .any(|a| a == "--await-initialize")
        };
        let resume = || Options {
            resume: Some("s".into()),
            ..Options::default()
        };
        assert!(awaits(resume()));
        assert!(awaits(Options {
            continue_conversation: true,
            ..Options::default()
        }));
        assert!(!awaits(Options::default()));
        // `resume: ""` is falsy.
        assert!(!awaits(Options {
            resume: Some(String::new()),
            ..Options::default()
        }));
        // An explicit executable; an empty one is the bundled lookup.
        assert!(!awaits(Options {
            path_to_claude_code_executable: Some("/bin/claude".into()),
            ..resume()
        }));
        assert!(awaits(Options {
            path_to_claude_code_executable: Some(PathBuf::new()),
            ..resume()
        }));
        // `--sdk-url`, in extraArgs (any value, a bare flag too, or a key
        // that carries it) or executableArgs.
        let extra = |k: &str, v: Option<&str>| Options {
            extra_args: IndexMap::from([(k.to_owned(), v.map(str::to_owned))]),
            ..resume()
        };
        assert!(!awaits(extra("sdk-url", Some("ws://h"))));
        assert!(!awaits(extra("sdk-url", None)));
        assert!(!awaits(extra("sdk-url=ws://h", None)));
        assert!(awaits(extra("sdk-urls", None)));
        assert!(awaits(extra("x-sdk-url", None)));
        let exec = |a: &str| Options {
            executable_args: vec![a.to_owned()],
            ..resume()
        };
        assert!(!awaits(exec("--sdk-url")));
        assert!(!awaits(exec("--sdk-url=ws://h")));
        assert!(awaits(exec("--sdk-urls")));
        assert!(awaits(exec("-sdk-url")));
        assert!(awaits(exec("x--sdk-url")));
    }

    fn env_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    /// SDK 0.3.352's `ProcessTransport`: `BUN_ENABLE_CRASH_REPORTING=0`
    /// unless `BUN_ENABLE_CRASH_REPORTING` or `BUN_CRASH_REPORT_URL` is
    /// non-empty; names match exactly, or in any case on Windows.
    #[test]
    fn bun_crash_reporting_is_off_unless_the_env_chose() {
        let run = |pairs: &[(&str, &str)], windows: bool| {
            let mut env = env_of(pairs);
            bun_crash_reporting_off(&mut env, windows);
            let mut out: Vec<(String, String)> = env.into_iter().collect();
            out.sort();
            out
        };
        let pairs = |pairs: &[(&str, &str)]| {
            let mut out: Vec<(String, String)> = env_of(pairs).into_iter().collect();
            out.sort();
            out
        };
        for windows in [false, true] {
            assert_eq!(
                run(&[("PATH", "/bin")], windows),
                pairs(&[("PATH", "/bin"), ("BUN_ENABLE_CRASH_REPORTING", "0")])
            );
            // A choice stays as it is.
            for kept in [
                &[("BUN_ENABLE_CRASH_REPORTING", "1")][..],
                &[("BUN_ENABLE_CRASH_REPORTING", "false")],
                &[("BUN_CRASH_REPORT_URL", "https://r.example")],
                &[
                    ("BUN_ENABLE_CRASH_REPORTING", ""),
                    ("BUN_CRASH_REPORT_URL", "https://r.example"),
                ],
            ] {
                assert_eq!(run(kept, windows), pairs(kept), "{kept:?}");
            }
            // Empty is no choice.
            assert_eq!(
                run(&[("BUN_ENABLE_CRASH_REPORTING", "")], windows),
                pairs(&[("BUN_ENABLE_CRASH_REPORTING", "0")])
            );
            assert_eq!(
                run(&[("BUN_CRASH_REPORT_URL", "")], windows),
                pairs(&[
                    ("BUN_CRASH_REPORT_URL", ""),
                    ("BUN_ENABLE_CRASH_REPORTING", "0")
                ])
            );
        }
        // Another case: a different variable, except on Windows.
        assert_eq!(
            run(&[("bun_enable_crash_reporting", "1")], false),
            pairs(&[
                ("bun_enable_crash_reporting", "1"),
                ("BUN_ENABLE_CRASH_REPORTING", "0")
            ])
        );
        assert_eq!(
            run(&[("bun_enable_crash_reporting", "1")], true),
            pairs(&[("bun_enable_crash_reporting", "1")])
        );
        assert_eq!(
            run(&[("Bun_Crash_Report_Url", "https://r.example")], true),
            pairs(&[("Bun_Crash_Report_Url", "https://r.example")])
        );
        assert_eq!(
            run(&[("bun_enable_crash_reporting", "")], true),
            pairs(&[("BUN_ENABLE_CRASH_REPORTING", "0")])
        );
        assert_eq!(
            run(&[("bun_crash_report_url", "")], true),
            pairs(&[
                ("bun_crash_report_url", ""),
                ("BUN_ENABLE_CRASH_REPORTING", "0")
            ])
        );
        // Through `to_env`: inherited and custom envs alike.
        let inherited = Options::default().env_over(|| env_of(&[("HOME", "/h")]));
        assert_eq!(inherited["BUN_ENABLE_CRASH_REPORTING"], "0");
        let custom = Options {
            env: Some(env_of(&[("BUN_CRASH_REPORT_URL", "https://r.example")])),
            ..Options::default()
        }
        .env_over(HashMap::new);
        assert!(!custom.contains_key("BUN_ENABLE_CRASH_REPORTING"));
    }

    /// SDK 0.3.333+ `mcpServersDelivery` (default `"initialize"`): external
    /// servers go in the `initialize` request, last, with
    /// `--await-initialize` and no `--mcp-config`; `"argv"`, a `--sdk-url`
    /// or no external server keeps the 0.3.327 launch.
    #[test]
    fn external_mcp_servers_go_in_initialize_by_default() {
        struct Srv;
        #[async_trait::async_trait]
        impl SdkMcpServer for Srv {
            async fn handle(&self, _m: Value) -> Option<Value> {
                None
            }
        }
        let ext = json!({"type": "stdio", "command": "echo", "env": {"TOKEN": "t"}});
        let with = |servers: Vec<(&str, McpServerConfig)>| Options {
            mcp_servers: servers
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
            ..Options::default()
        };
        let launch = |o: &Options| {
            let args = o.to_args().unwrap();
            let init = o.initialize_request(None, None);
            (
                args.iter().any(|a| a == "--mcp-config"),
                args.iter().any(|a| a == "--await-initialize"),
                init.get("mcpServers").cloned(),
                init.as_object().unwrap().keys().next_back().cloned(),
            )
        };
        let o = with(vec![
            ("ext", McpServerConfig::External(ext.clone())),
            ("sdk", McpServerConfig::Sdk(Arc::new(Srv))),
        ]);
        assert_eq!(
            launch(&o),
            (
                false,
                true,
                Some(json!({"ext": ext})),
                Some("mcpServers".to_owned())
            )
        );
        let explicit = Options {
            mcp_servers_delivery: Some(Delivery::Initialize),
            ..o.clone()
        };
        assert_eq!(launch(&explicit), launch(&o));
        let argv = Options {
            mcp_servers_delivery: Some(Delivery::Argv),
            ..o.clone()
        };
        assert_eq!(
            launch(&argv),
            (true, false, None, Some("systemPrompt".to_owned()))
        );
        let sdk_url = Options {
            extra_args: IndexMap::from([("sdk-url".to_owned(), Some("ws://h".to_owned()))]),
            ..o.clone()
        };
        assert_eq!(
            launch(&sdk_url),
            (true, false, None, Some("systemPrompt".to_owned()))
        );
        // Only in-process servers: nothing to deliver.
        let sdk_only = with(vec![("sdk", McpServerConfig::Sdk(Arc::new(Srv)))]);
        assert_eq!(
            launch(&sdk_only),
            (false, false, None, Some("systemPrompt".to_owned()))
        );
    }

    /// `askWhenAutoModeCannotCheck` goes in `initialize` after
    /// `perTaskStopAffordance` (SDK 0.3.339).
    #[test]
    fn ask_when_auto_mode_cannot_check_follows_per_task_stop_affordance() {
        let o = Options {
            per_task_stop_affordance: Some(true),
            ask_when_auto_mode_cannot_check: Some(true),
            ..Options::default()
        };
        let init = o.initialize_request(None, None);
        let keys: Vec<&String> = init.as_object().unwrap().keys().collect();
        let at = |k: &str| keys.iter().position(|x| *x == k).unwrap();
        assert_eq!(
            at("askWhenAutoModeCannotCheck"),
            at("perTaskStopAffordance") + 1
        );
        assert_eq!(init["askWhenAutoModeCannotCheck"], true);
        assert!(
            Options::default()
                .initialize_request(None, None)
                .get("askWhenAutoModeCannotCheck")
                .is_none()
        );
    }

    #[test]
    fn initialize_delivery_moves_external_servers_off_argv() {
        let mut o = Options::default();
        o.mcp_servers.insert(
            "ext".into(),
            McpServerConfig::External(json!({
                "type": "http",
                "url": "https://example.com/mcp",
                "headers": {"Authorization": "Bearer secret"}
            })),
        );
        o.mcp_servers_delivery = Some(Delivery::Initialize);

        let args = o.to_args().unwrap();
        assert!(!args.iter().any(|a| a == "--mcp-config"), "{args:?}");
        assert!(args.iter().any(|a| a == "--await-initialize"), "{args:?}");

        let init = o.initialize_request(None, None);
        assert_eq!(
            init["mcpServers"],
            json!({
                "ext": {
                    "type": "http",
                    "url": "https://example.com/mcp",
                    "headers": {"Authorization": "Bearer secret"}
                }
            })
        );

        // Without external servers, initialize delivery is a no-op.
        let empty = Options {
            mcp_servers_delivery: Some(Delivery::Initialize),
            ..Options::default()
        };
        let empty_args = empty.to_args().unwrap();
        assert!(!empty_args.iter().any(|a| a == "--await-initialize"));
        assert!(
            empty
                .initialize_request(None, None)
                .get("mcpServers")
                .is_none()
        );
    }
}
