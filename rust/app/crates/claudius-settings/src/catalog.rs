//! The SDK settings catalog (`app/settings/page.tsx:1001`): the Claude Code
//! `settings.json` keys the page shows as labeled fields, grouped into
//! sections (`CATALOG_SECTIONS`, page.tsx:1498). The table is
//! `SDK_SETTINGS_CATALOG` (page.tsx:1022) word for word, generated from the
//! TS; keep it in step when the TS table changes. The rules a field's
//! control follows (`CatalogField`, page.tsx:1715) are the pure functions
//! below; `catalog_value` and friends return the value to write, `None`
//! meaning "remove the key" (the TS's `undefined`).

use serde_json::{Map, Value};

/// `CatalogType` (page.tsx:1012).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogType {
    Boolean,
    Number,
    String,
    /// `"string[]"`.
    StringList,
    Enum,
}

/// `SettingMeta` (page.tsx:1013).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingMeta {
    pub key: &'static str,
    pub ty: CatalogType,
    pub section: &'static str,
    pub desc: &'static str,
    pub deprecated: bool,
    pub options: &'static [&'static str],
    pub placeholder: Option<&'static str>,
}

const fn meta(
    key: &'static str,
    ty: CatalogType,
    section: &'static str,
    desc: &'static str,
) -> SettingMeta {
    SettingMeta {
        key,
        ty,
        section,
        desc,
        deprecated: false,
        options: &[],
        placeholder: None,
    }
}

impl SettingMeta {
    const fn options(mut self, options: &'static [&'static str]) -> Self {
        self.options = options;
        self
    }

    const fn placeholder(mut self, placeholder: &'static str) -> Self {
        self.placeholder = Some(placeholder);
        self
    }

    const fn deprecated(mut self) -> Self {
        self.deprecated = true;
        self
    }
}

/// `SDK_SETTINGS_CATALOG` (page.tsx:1022), in the TS order.
pub const SDK_SETTINGS_CATALOG: [SettingMeta; 61] = [
    meta("advisorModel", CatalogType::String, "Model & behavior", "Advisor model for the server-side advisor tool.").placeholder("opus"),
    meta("language", CatalogType::String, "Model & behavior", "Preferred language for Claude responses and voice dictation (e.g., \"japanese\", \"spanish\")").placeholder("japanese"),
    meta("fastMode", CatalogType::Boolean, "Model & behavior", "When true, fast mode is enabled. When absent or false, fast mode is off. On Google Cloud a saved value is ignored: use /fast each session."),
    meta("autoContinueAtUsageLimit", CatalogType::Boolean, "Model & behavior", "When true, a session paused at the usage limit continues automatically once the limit resets."),
    meta("workflowSizeGuideline", CatalogType::Enum, "Model & behavior", "Advisory size guideline for \"ultracode\" (Dynamic Workflows) — how large a fan-out the model should aim for when it plans a workflow run. Absent leaves the SDK default.").options(&["unrestricted", "small", "medium", "large"]),
    meta("modelPicker", CatalogType::String, "Model & behavior", "Curate the /model picker with an ordered, labeled list of models (any id spelling, including Vertex/Bedrock ids) — appended to or replacing the built-in lineup."),
    meta("modelPricing", CatalogType::String, "Cost & pricing", "Organization-contracted per-model $/MT rates and/or a discount multiplier, used on the Cost page instead of LiteLLM list price where a rate matches."),
    meta("alwaysThinkingEnabled", CatalogType::Boolean, "Thinking & effort", "When false, thinking is disabled. When absent or true, thinking is enabled automatically for supported models."),
    meta("showThinkingSummaries", CatalogType::Boolean, "Thinking & effort", "Request API-side thinking summaries and show them in the conversation and in the transcript view (ctrl+o). Set explicitly to override the default for your install."),
    meta("effortLevel", CatalogType::Enum, "Thinking & effort", "Persisted effort level — the legacy fallback for supported models. A per-model effort set with /effort (stored under modelSettings.<model>.effortLevel) takes precedence, and newer models (e.g. Opus 5.5) use only the per-model value, ignoring this one.").options(&["low", "medium", "high", "xhigh"]),
    meta("maxEffortLevel", CatalogType::Enum, "Thinking & effort", "Maximum effort level. Anything above it is clamped to it, on every provider including Bedrock, Vertex and Foundry.").options(&["low", "medium", "high", "xhigh", "max"]),
    meta("lockedEffortLevel", CatalogType::Enum, "Thinking & effort", "Effort level that people cannot change: it applies instead of /effort, --effort, CLAUDE_CODE_EFFORT_LEVEL, effortLevel, and the effort of skills and agents. A lower maxEffortLevel in managed settings still applies, and a model without the level runs at the nearest one it has. Intended for managed settings; use effortLevel for a starting value people can change.").options(&["low", "medium", "high", "xhigh"]),
    meta("autoCompactEnabled", CatalogType::Boolean, "Context & compaction", "Automatically compact conversation when context fills"),
    meta("autoCompactWindow", CatalogType::Number, "Context & compaction", "Auto-compact window size"),
    meta("idleCompaction", CatalogType::Boolean, "Context & compaction", "Set to false to stop Claude Code from compacting a long conversation while the session is idle, or before your first message when you resume one whose prompt cache has expired. Defaults to true."),
    meta("promptCacheTtl", CatalogType::Enum, "Context & compaction", "Prompt cache TTL for the main conversation (interactive, -p and SDK turns, plus the helpers that run inline with it): \"5m\" or \"1h\". Unset = automatic: 1 hour on a Claude subscription within its usage limits, 5 minutes on an API key, Bedrock, Vertex or Foundry. 1-hour cache writes are billed at a higher rate; the cache stays warm across longer breaks. The CLAUDE_CODE_PROMPT_CACHE_TTL environment variable takes precedence.").options(&["5m", "1h"]),
    meta("subagentPromptCacheTtl", CatalogType::Enum, "Context & compaction", "Prompt cache TTL for everything outside the main conversation — subagents, workflows, background and helper requests: \"5m\" or \"1h\". Unset = automatic (5 minutes unless ENABLE_PROMPT_CACHING_1H=1). The CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL environment variable takes precedence.").options(&["5m", "1h"]),
    meta("cleanupPeriodDays", CatalogType::Number, "Storage & sessions", "Number of days to retain chat transcripts before automatic cleanup (default: 30). Minimum 1. Use a large value for long retention; use --no-session-persistence to disable transcript writes entirely. Cleanup deletes data only on this computer, not anything stored by Anthropic.").placeholder("30"),
    meta("desktopSessionCleanupPeriodDays", CatalogType::Number, "Storage & sessions", "Retention ceiling (days) for session transcripts written by a desktop-host surface (Claude Desktop, Cowork), which are otherwise exempt from cleanupPeriodDays. 0 (default) = no ceiling, kept until deleted another way. Does not affect Claudius's own transcripts.").placeholder("0"),
    meta("feedbackSurveyRate", CatalogType::Number, "Storage & sessions", "Probability (0–1) that the session quality survey appears when eligible. 0.05 is a reasonable starting point.").placeholder("0.05"),
    meta("feedbackDrafts", CatalogType::Enum, "Storage & sessions", "Deprecated (SDK 0.3.347): Claude no longer drafts feedback, so this has no effect. Settings files that still hold it keep loading.").options(&["notify", "quiet", "off"]),
    meta("respectGitignore", CatalogType::Boolean, "Files", "Whether file picker should respect .gitignore files (default: true). Note: .ignore files are always respected."),
    meta("attribution", CatalogType::Boolean, "Git", "Attribution in commits and PRs. Default shows the standard Claude Code attribution; \"Hidden\" writes `attribution: false` to suppress all of it (same as empty commit/PR text and no session link). For per-field customization (custom commit/PR text, session URL), edit the object form as raw JSON in the \"Other\" section below. Supersedes the deprecated includeCoAuthoredBy."),
    meta("attributionProject", CatalogType::String, "Git", "The claude.ai Project this session names for your organization's usage reports: the Project's ID, starting with \"claude_proj_\" or \"chan_\", or the UUID of a \"claude_proj_\" Project. An empty string names none and stops lower-precedence files from naming one. Only sent when Claude Code uses your claude.ai login and connects directly to the Anthropic API — except through a Claude apps gateway that sets admin.billing_group_tag, where the value names the session's billing group instead. CLAUDE_CODE_ATTRIBUTION_PROJECT takes precedence.").placeholder("claude_proj_…"),
    meta("includeCoAuthoredBy", CatalogType::Boolean, "Git", "Deprecated — use `attribution` instead. Include Claude's `Co-Authored-By: Claude <noreply@anthropic.com>` trailer in commits and PRs (default: true). Turn off to omit it.").deprecated(),
    meta("includeGitInstructions", CatalogType::Boolean, "Git", "Include built-in commit and PR workflow instructions in Claude's system prompt (default: true)"),
    meta("prUrlTemplate", CatalogType::String, "Git", "URL template for PR links in the footer badge and inline messages. Placeholders: {host} {owner} {repo} {number} {url}.").placeholder("https://reviews.example.com/{owner}/{repo}/pull/{number}"),
    meta("enableAllProjectMcpServers", CatalogType::Boolean, "MCP", "Whether to automatically approve all MCP servers in the project"),
    meta("enabledMcpjsonServers", CatalogType::StringList, "MCP", "List of approved MCP servers from .mcp.json").placeholder("server-a, server-b"),
    meta("disabledMcpjsonServers", CatalogType::StringList, "MCP", "List of rejected MCP servers from .mcp.json").placeholder("server-c"),
    meta("prependPlugins", CatalogType::StringList, "Plugins", "Managed plugins (plugin@marketplace ids) whose hooks run first, outermost, in the listed order. Managed-settings-only (or user settings when no managed tier exists).").placeholder("plugin@marketplace"),
    meta("appendPlugins", CatalogType::StringList, "Plugins", "Managed plugins (plugin@marketplace ids) whose hooks run last among plugins, innermost, in the listed order. Managed-settings-only (or user settings when no managed tier exists).").placeholder("plugin@marketplace"),
    meta("skillListingMaxDescChars", CatalogType::Number, "Skills", "Per-skill description character cap in the skill listing sent to Claude (default: 1536). Descriptions longer than this are truncated. Raise to opt in to higher per-turn context cost.").placeholder("1536"),
    meta("skillListingBudgetFraction", CatalogType::Number, "Skills", "Fraction of the context window (in characters) reserved for the skill listing sent to Claude (default: 0.01 = 1%). When the listing exceeds this, descriptions are shortened to fit. Raise to opt in to higher per-turn context cost.").placeholder("0.01"),
    meta("disableSkillShellExecution", CatalogType::Boolean, "Skills", "Disable inline shell execution in skills and custom slash commands from user, project, or plugin sources. Commands are replaced with a placeholder instead of being run."),
    meta("skipDangerousModePermissionPrompt", CatalogType::Boolean, "Permissions", "Whether the user has accepted the bypass permissions mode dialog"),
    meta("disableAutoMode", CatalogType::Enum, "Permissions", "Disable Auto mode (the autonomous permission mode) entirely — hides \"Auto\" from the mode picker and the Shift+Tab cycle. Default/absent leaves Auto mode available. Matches the SDK's single-literal key exactly (no separate \"enabled\" value).").options(&["disable"]),
    meta("skipAutoPermissionPrompt", CatalogType::Boolean, "Permissions", "Whether the user has accepted the auto mode opt-in dialog"),
    meta("useAutoModeDuringPlan", CatalogType::Boolean, "Permissions", "Whether plan mode uses auto mode semantics when auto mode is available (SDK default: true)"),
    meta("crossSessionInbound", CatalogType::Enum, "Collaboration", "How inbound cross-session SendMessage peer turns (a SendMessage fired from another of your sessions, for agent-to-agent communication) are handled here: 'accept' delivers them so Claude may act, 'hold' parks them for your review without letting Claude act, 'refuse' opts this session out. Default/absent uses the SDK's permission-mode parity (auto-deliver only when the sender's mode class matches yours). An SDK session with CLAUDE_CONFIG_DIR set that loads no user settings refuses messages from sessions of another config directory unless this is 'accept'.").options(&["accept", "hold", "refuse"]),
    meta("dialogExpiry", CatalogType::Enum, "Dialogs & messaging", "Max time a permission/user dialog forwarded to a remote client stays parked awaiting an answer, and how long a HELD cross-session message awaits approval, before either resolves to its safe no-action default (cancelled / dropped-with-denial). Most dialogs default to 5m (default/absent); \"never\" disables the deadline. Local-only permission prompts are unaffected.").options(&["60s", "5m", "10m", "never"]),
    meta("defaultShell", CatalogType::Enum, "Shell", "Default shell for input-box ! commands. Defaults to 'bash' on all platforms (no Windows auto-flip).").options(&["bash", "powershell"]),
    meta("disableWindowsBashCommandSplit", CatalogType::Boolean, "Shell", "Windows only. Keep every Bash command in a single argument to bash so endpoint security tools that match text in process command lines see it whole. Otherwise Claude Code may split a long command over several arguments. With true, a command of about 7,000 characters or more (fewer if full of quotes) may reach bash cut short and usually fails with a syntax error. Only honored from managed settings; ignored in user, project, local and --settings sources."),
    meta("disableReplyCheck", CatalogType::Boolean, "Dialogs & messaging", "Disable the reply check in Claude Tag sessions on a self-hosted runner. The check re-prompts Claude (at most four times a turn) when a turn ends without a call to one of Claude Tag's reply tools. It is not a hook, so disableAllHooks does not affect it."),
    meta("bashEditDiffEnabled", CatalogType::Boolean, "Shell", "Whether the Bash tool shows a diff of the files a Bash command changed (PostToolUse Bash hooks get the changed-file list in tool_response). Set to false to turn that off. Default: off, except in auto and bypassPermissions modes when the Bash tool handles file edits or the model's configuration turns it on. Only user, flag or policy settings can turn it on in other modes."),
    meta("bashOutputMaxChars", CatalogType::Number, "Shell", "How many characters of a successful Bash/PowerShell command's output Claude receives inline (default 30000; clamps to 4000-128000). Output past this is saved to a file and Claude receives a short preview plus the path. Replaces BASH_MAX_OUTPUT_LENGTH, which on its own only sizes the read-back window.").placeholder("30000"),
    meta("taskOutputMaxChars", CatalogType::Number, "Shell", "Deprecated: no longer has any effect (the TaskOutput tool was removed). Read a background task's output file with the Read tool instead.").placeholder("32000"),
    meta("keybindingFlavor", CatalogType::Enum, "Shell", "Deprecated as of Claude Code 2.1.261 — no longer has any effect; the CLI's own prompt always follows Bash (readline) word-editing conventions now. Safe to remove; kept here only so an existing value in settings.json is visible and editable.").options(&["classic", "readline"]),
    meta("timeFormat", CatalogType::String, "Display", "Clock format for Claudius's message timestamps and turn-end clock (and the CLI's own UI): \"auto\" (default, follows the locale), \"12-hour\", \"24-hour\", \"24-hour-utc\", or a strftime pattern such as \"%H:%M\" (any value containing \"%\"). A strftime pattern applies only in the CLI; in the browser it falls back to the locale clock, but \"timeZone\" below is still honored.").placeholder("auto"),
    meta("timeZone", CatalogType::String, "Display", "IANA time zone for Claudius's message timestamps and turn-end clock (and the CLI's own UI), e.g. \"UTC\" or \"Europe/Dublin\". Default: the system time zone. An unrecognized name is ignored.").placeholder("UTC"),
    meta("maxProseWidth", CatalogType::Number, "Display", "Maximum width, in columns, of the prose in Claude's responses (paragraphs, headings, lists, blockquotes). Minimum 40; tables and code blocks keep full width. Unset uses the full chat-column width. Applies in Claudius's browser UI (each column ≈ one character) and in the CLI's own TUI.").placeholder("(full width)"),
    meta("prefersReducedMotion", CatalogType::Boolean, "Display", "Reduce or disable animations for accessibility (spinner shimmer, the running-tool dot, flash effects). Your OS 'Reduce motion' setting is always honored; turning this on forces reduced motion even when the OS doesn't request it."),
    meta("forceLoginMethod", CatalogType::Enum, "Authentication", "Force a specific login method: \"claudeai\" for a Claude subscription (individual, Team, or Enterprise plans), \"console\" for Console billing, \"gateway\" for the Cloud gateway OIDC device flow (paired with forceLoginGatewayUrl).").options(&["claudeai", "console", "gateway"]),
    meta("forceLoginGatewayUrl", CatalogType::String, "Authentication", "Cloud gateway URL to pre-fill and auto-connect to during login, alongside forceLoginMethod: \"gateway\". Honored only from admin-controlled managed settings.").placeholder("https://gateway.example.com"),
    meta("gatewayInternalNetworks", CatalogType::StringList, "Authentication", "IPv4 CIDR blocks (at most 4, each /8 to /32) your Cloud gateway sits in, letting /login reach a gateway numbered from your organization's public range. Managed-settings-only.").placeholder("203.0.113.0/24"),
    meta("apiKeyHelper", CatalogType::String, "Authentication", "Path to a script that outputs authentication values").placeholder("/path/to/key-helper.sh"),
    meta("customHeadersHelper", CatalogType::String, "Authentication", "Command that outputs a JSON object of HTTP headers to add to model requests. Set in managed settings (or MDM), it also adds them to sign-in, token refresh and settings requests to a Claude apps gateway; requests that carry them follow no redirect. Re-runs in the background after 5 minutes (CLAUDE_CODE_CUSTOM_HEADERS_HELPER_TTL_MS).").placeholder("/path/to/headers-helper.sh"),
    meta("proxyAuthHelper", CatalogType::String, "Authentication", "Shell command that outputs a Proxy-Authorization header value (EAP)"),
    meta("awsCredentialExport", CatalogType::String, "Authentication", "Path to a script that exports AWS credentials").placeholder("/path/to/aws-creds.sh"),
    meta("awsAuthRefresh", CatalogType::String, "Authentication", "Path to a script that refreshes AWS authentication").placeholder("/path/to/aws-refresh.sh"),
    meta("gcpAuthRefresh", CatalogType::String, "Authentication", "Command to refresh GCP authentication (e.g., gcloud auth application-default login)").placeholder("gcloud auth application-default login"),
];

/// `CATALOG_SECTIONS` (page.tsx:1498): the catalog grouped by section, each
/// section where its first key sits and its keys in table order.
pub fn catalog_sections() -> Vec<(&'static str, Vec<&'static SettingMeta>)> {
    let mut out: Vec<(&'static str, Vec<&'static SettingMeta>)> = Vec::new();
    for m in &SDK_SETTINGS_CATALOG {
        match out.iter_mut().find(|(s, _)| *s == m.section) {
            Some((_, metas)) => metas.push(m),
            None => out.push((m.section, vec![m])),
        }
    }
    out
}

/// `CATALOG_KEYS.has(key)` (page.tsx:1497).
pub fn is_catalog_key(key: &str) -> bool {
    SDK_SETTINGS_CATALOG.iter().any(|m| m.key == key)
}

/// `KNOWN_KEYS` (page.tsx:977): the keys the page's own sections edit (or
/// keep out of "Other").
pub const KNOWN_KEYS: [&str; 21] = [
    "model",
    "theme",
    "outputStyle",
    "statusLine",
    "permissions",
    "hooks",
    "mcpServers",
    "autoMemoryEnabled",
    "autoDreamEnabled",
    "autoMemoryDirectory",
    "promptSuggestionEnabled",
    "emojiCompletionEnabled",
    "spellcheckEnabled",
    "showMessageTimestamps",
    "sessionRecapEnabled",
    "queueDispatchMode",
    "claudeMdExcludes",
    "enabledPlugins",
    "env",
    "disableAllHooks",
    "worktree",
];

/// `OtherEditor`'s filter (page.tsx:1512): a key neither known nor in the
/// catalog, or an `attribution` that holds an object (its catalog control
/// steps aside for it).
pub fn is_other_key(key: &str, value: &Value) -> bool {
    (!KNOWN_KEYS.contains(&key) && !is_catalog_key(key))
        || (key == "attribution" && matches!(value, Value::Object(_) | Value::Array(_)))
}

/// The rows "Other" lists (`Object.entries(draft).filter(…)`), in JS key
/// order (array-index keys first).
pub fn other_entries(draft: &Value) -> Vec<(String, Value)> {
    let Some(map) = draft.as_object() else {
        return Vec::new();
    };
    claudius_agent::js::own_keys_order(map)
        .into_iter()
        .filter(|(k, v)| is_other_key(k, v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The page's `update({ [key]: value })` (page.tsx:164): `Some` sets the
/// key (in place when it's there, else last), `None` (the TS's
/// `undefined`) removes it. `None` when `settings` isn't an object.
pub fn update_key(settings: &Value, key: &str, value: Option<Value>) -> Option<Value> {
    let mut next: Map<String, Value> = settings.as_object()?.clone();
    match value {
        Some(v) => {
            next.insert(key.to_owned(), v);
        }
        None => {
            next.shift_remove(key);
        }
    }
    Some(Value::Object(next))
}

/// The boolean field's `<select>` (page.tsx:1754): "Default" for anything
/// but `true` / `false`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolChoice {
    Default,
    On,
    Off,
}

impl BoolChoice {
    /// The `<option>`s, in order.
    pub const ALL: [BoolChoice; 3] = [BoolChoice::Default, BoolChoice::On, BoolChoice::Off];

    /// `cur` (page.tsx:1754).
    pub fn of(value: Option<&Value>) -> Self {
        match value {
            Some(Value::Bool(true)) => BoolChoice::On,
            Some(Value::Bool(false)) => BoolChoice::Off,
            _ => BoolChoice::Default,
        }
    }

    /// The option's text.
    pub fn label(self) -> &'static str {
        match self {
            BoolChoice::Default => "Default",
            BoolChoice::On => "On (true)",
            BoolChoice::Off => "Off (false)",
        }
    }

    /// What picking it writes (`None`: the key is removed).
    pub fn value(self) -> Option<Value> {
        match self {
            BoolChoice::Default => None,
            BoolChoice::On => Some(Value::Bool(true)),
            BoolChoice::Off => Some(Value::Bool(false)),
        }
    }
}

/// The enum field's selected option (page.tsx:1769): the value when it's a
/// string, else "Default" (`None`).
pub fn enum_current(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

/// The enum field's pick: `e.target.value || undefined` (page.tsx:1770).
pub fn enum_value(choice: Option<&str>) -> Option<Value> {
    choice
        .filter(|c| !c.is_empty())
        .map(|c| Value::String(c.to_owned()))
}

/// What a number field's text means (page.tsx:1787).
#[derive(Clone, Debug, PartialEq)]
pub enum NumberEdit {
    /// Empty: the key is removed.
    Remove,
    /// A number to write.
    Set(Value),
    /// Not a number: the draft keeps what it had.
    Ignore,
}

/// `""` removes the key; `Number(text)` sets it when it's a finite
/// number. A browser's `type="number"` input reads blank as `""` and lets
/// only numbers through, so anything else (`NaN`, `Infinity`) leaves the
/// draft alone here.
pub fn number_edit(text: &str) -> NumberEdit {
    if claudius_agent::js::trim(text).is_empty() {
        return NumberEdit::Remove;
    }
    let n = claudius_agent::js::to_number(text);
    if !n.is_finite() {
        return NumberEdit::Ignore;
    }
    NumberEdit::Set(claudius_core::js_num(n))
}

/// A number field's text: `typeof value === "number" ? value : ""`.
pub fn number_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::Number(n)) => {
            claudius_agent::js::number_to_string(n.as_f64().unwrap_or(f64::NAN))
        }
        _ => String::new(),
    }
}

/// `stringListSettingValue(value)` (lib/shared/string-list-setting.ts):
/// an array's items as `String(x)`, a non-blank string as a one-item
/// list (CC 2.1.299), else nothing.
pub fn string_list_setting_value(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .map(|x| claudius_agent::js::to_string(Some(x)))
            .collect(),
        Some(Value::String(s)) if !claudius_agent::js::trim(s).is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// The string-list field's text: the list joined with `", "`.
pub fn string_list_text(value: Option<&Value>) -> String {
    string_list_setting_value(value).join(", ")
}

/// The string-list field's edit (page.tsx:1802): split on commas, trimmed,
/// blanks dropped; an empty list removes the key.
pub fn string_list_value(text: &str) -> Option<Value> {
    let list: Vec<Value> = text
        .split(',')
        .map(claudius_agent::js::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_owned()))
        .collect();
    (!list.is_empty()).then_some(Value::Array(list))
}

/// The string field's text: the value when it's a string, else `""`.
pub fn string_text(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// The string field's edit: `e.target.value || undefined` (page.tsx:1817).
pub fn string_value(text: &str) -> Option<Value> {
    (!text.is_empty()).then(|| Value::String(text.to_owned()))
}

/// The field's badge (page.tsx:1823): `value !== undefined`.
pub fn is_set(value: Option<&Value>) -> bool {
    value.is_some()
}

/// `AttributionFieldState` (lib/shared/attribution-setting.ts).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttributionState {
    /// An object (a per-field config): the control steps aside.
    Custom,
    /// `false`: all attribution hidden.
    Hidden,
    /// Absent, `true`, or anything else.
    Default,
}

/// `attributionFieldState(value)`.
pub fn attribution_field_state(value: Option<&Value>) -> AttributionState {
    match value {
        Some(Value::Object(_) | Value::Array(_)) => AttributionState::Custom,
        Some(Value::Bool(false)) => AttributionState::Hidden,
        _ => AttributionState::Default,
    }
}

/// The attribution `<select>`'s pick (page.tsx:2556): "hidden" writes
/// `false`, "default" removes the key (never `true`).
pub fn attribution_value(hidden: bool) -> Option<Value> {
    hidden.then_some(Value::Bool(false))
}

/// `ModelPickerCatalogField`'s commit (page.tsx:2069): kept while it has a
/// row or replaces the built-in lineup, else the key is removed.
pub fn model_picker_value(next: Map<String, Value>) -> Option<Value> {
    let has_options = next
        .get("options")
        .and_then(Value::as_array)
        .is_some_and(|o| !o.is_empty());
    let replace = next.get("replaceBuiltInOptions") == Some(&Value::Bool(true));
    (has_options || replace).then_some(Value::Object(next))
}

/// `ModelPricingCatalogField`'s commit (page.tsx:2000): kept while it has a
/// rate or a finite `discountMultiplier`, else the key is removed.
pub fn model_pricing_value(next: Map<String, Value>) -> Option<Value> {
    let has_rates = next
        .get("rates")
        .and_then(Value::as_object)
        .is_some_and(|r| !r.is_empty());
    let has_discount = next
        .get("discountMultiplier")
        .and_then(Value::as_f64)
        .is_some_and(f64::is_finite);
    (has_rates || has_discount).then_some(Value::Object(next))
}

/// The pricing multiplier's warning (page.tsx:2081): `None` within
/// `(0, max]`.
pub fn pricing_multiplier_warning(value: Option<&Value>) -> Option<String> {
    let max = claudius_core::cost_pricing::MODEL_PRICING_MULTIPLIER_MAX;
    let m = value.and_then(Value::as_f64).filter(|m| m.is_finite())?;
    if m <= 0.0 {
        Some("0 or negative — ignored; the base cost is used unmultiplied.".to_owned())
    } else if m > max {
        let max = claudius_agent::js::number_to_string(max);
        Some(format!(
            "Effective: {max}x — values above {max} clamp to it on the Cost page."
        ))
    } else {
        None
    }
}
