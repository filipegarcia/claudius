//! The TS helpers `handleSend` and `runNative` call, each citing its
//! source: `lib/shared/slash-commands.ts` (`findSlashCommand`,
//! `isSlashCommandHead`, `userCommandShadowsBuiltin`,
//! `resolveFastCommandArgs`), `lib/shared/slash-help.ts` (`isHelpRequest`,
//! `helpTopic`, `isGoalClear`), `lib/shared/effort-flags.ts`
//! (`parseEffortArgs`), `lib/shared/effort-wait-note.ts`
//! (`effortToastText`), `lib/shared/rename-warning.ts`
//! (`renameToastText`), `lib/shared/fork-worktree.ts` (`forkSlug`,
//! `forkConfirmation`), `lib/shared/reload-plugins.ts`
//! (`describeReloadPluginsResult`) and `lib/shared/advisor.ts`
//! (`resolveAdvisorCommandArg`, `normalizeAdvisorChoice`, `advisorFamily`,
//! `badgeAdvisorLabel`).
//!
//! No regex is compiled: each pattern is matched by hand (JS `\s` is
//! [`is_js_space`]).

use claudius_agent::js::{parse_int, to_string, trim};
use serde_json::Value;

use crate::rules::is_js_space;
use crate::slash::{Handler, SLASH_COMMANDS, SdkCommand, SlashCommand};

/// `findSlashCommand(nameOrAlias)` (slash-commands.ts:297): `ALIAS_INDEX`
/// sets each row's name, then its aliases, in table order, so a later row
/// wins a shared key.
pub fn find_slash_command(name_or_alias: &str) -> Option<&'static SlashCommand> {
    SLASH_COMMANDS
        .iter()
        .rev()
        .find(|c| c.name == name_or_alias || c.aliases.contains(&name_or_alias))
}

/// `isSlashCommandHead(head)` (slash-commands.ts:311):
/// `/^[a-zA-Z0-9][a-zA-Z0-9:_-]*$/`.
pub fn is_slash_command_head(head: &str) -> bool {
    let mut chars = head.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-'))
}

/// `trimmed.slice(1).split(/\s+/, 1)[0] ?? ""` (ChatSurface.tsx:1971):
/// the text up to the first JS whitespace (`""` when it starts with one).
pub fn first_token(s: &str) -> &str {
    s.find(is_js_space).map_or(s, |i| &s[..i])
}

/// The private `SHADOWABLE_BUILTIN_DIALOGS` (slash-commands.ts:362).
const SHADOWABLE_BUILTIN_DIALOGS: [&str; 4] = ["usage", "cost", "stats", "context"];

/// `userCommandShadowsBuiltin(head, sdkCommands)` (slash-commands.ts:373):
/// an SDK row of a built-in dialog's name with no `builtin: true` row of
/// that name beside it.
pub fn user_command_shadows_builtin(head: &str, sdk_commands: Option<&[SdkCommand]>) -> bool {
    let Some(sdk) = sdk_commands else {
        return false;
    };
    if !SHADOWABLE_BUILTIN_DIALOGS.contains(&head) {
        return false;
    }
    let rows: Vec<&SdkCommand> = sdk.iter().filter(|c| c.name == head).collect();
    let marked = |c: &&SdkCommand| c.builtin == Value::Bool(true);
    let has_unmarked = rows.iter().any(|c| !marked(c));
    let has_marked = rows.iter().any(marked);
    has_unmarked && !has_marked
}

/// `resolveFastCommandArgs(args)` (slash-commands.ts:396): whether a bare
/// `/fast` opens the picker (`true`) or is forwarded.
pub fn fast_opens_picker(args: &str) -> bool {
    trim(args).is_empty()
}

/// `isHelpRequest(args)` (slash-help.ts:19).
pub fn is_help_request(args: &str) -> bool {
    let a = trim(args).to_lowercase();
    a == "--help" || a == "-h"
}

/// `helpTopic(args)` (slash-help.ts:28): the first word, its leading
/// slashes dropped, lowercased; `None` for a bare `/help`.
pub fn help_topic(args: &str) -> Option<String> {
    let first = first_token(trim(args));
    let name = first.trim_start_matches('/').to_lowercase();
    (!name.is_empty()).then_some(name)
}

/// `isGoalClear(args)` (slash-help.ts:49).
pub fn is_goal_clear(args: &str) -> bool {
    trim(args).to_lowercase() == "clear"
}

/// `EffortCommand` (effort-flags.ts:59).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EffortCommand {
    Level { level: String, session_only: bool },
    Ultracode { on: bool },
    Show,
    Invalid { message: String },
}

const EFFORT_LEVELS: [&str; 6] = ["low", "medium", "high", "xhigh", "max", "auto"];

const EFFORT_USAGE: &str =
    "Usage: /effort <low|medium|high|xhigh|max|auto> [s] or /effort ultracode on|off";

/// The levels `/effort` takes, for [`super::SendFacts::effort_waits`].
pub fn effort_levels() -> &'static [&'static str] {
    &EFFORT_LEVELS
}

/// `a.split(/\s+/)`: JS whitespace runs (the input is trimmed, so no
/// empty edges).
fn split_ws(a: &str) -> Vec<&str> {
    a.split(is_js_space).filter(|p| !p.is_empty()).collect()
}

/// `parseEffortArgs(args)` (effort-flags.ts:76).
pub fn parse_effort_args(args: &str) -> EffortCommand {
    let a = trim(args).to_lowercase();
    if a.is_empty() {
        return EffortCommand::Show;
    }
    let parts = split_ws(&a);
    if parts[0] == "ultracode" {
        return match parts.get(1) {
            Some(&"on") => EffortCommand::Ultracode { on: true },
            Some(&"off") => EffortCommand::Ultracode { on: false },
            _ => EffortCommand::Invalid {
                message: "Usage: /effort ultracode on|off".into(),
            },
        };
    }
    if EFFORT_LEVELS.contains(&parts[0]) {
        if parts.len() == 1 {
            return EffortCommand::Level {
                level: parts[0].into(),
                session_only: false,
            };
        }
        if parts.len() == 2 && (parts[1] == "s" || parts[1] == "session") {
            return EffortCommand::Level {
                level: parts[0].into(),
                session_only: true,
            };
        }
    }
    EffortCommand::Invalid {
        message: EFFORT_USAGE.into(),
    }
}

/// `effortToastText(base, waits)` (effort-wait-note.ts).
pub fn effort_toast_text(base: &str, waits: bool) -> String {
    if waits {
        format!("{base} \u{b7} may wait for your next message")
    } else {
        base.to_owned()
    }
}

/// `renameToastText(warning)` (rename-warning.ts): a falsy warning is
/// `"Renamed"`.
pub fn rename_toast_text(warning: Option<&Value>) -> String {
    match warning {
        Some(w) if claudius_agent::js::truthy(w) => {
            let w = to_string(Some(w));
            let units: Vec<u16> = w.encode_utf16().collect();
            let first = String::from_utf16_lossy(&units[..1.min(units.len())]).to_lowercase();
            let rest = String::from_utf16_lossy(&units[1.min(units.len())..]);
            format!("Renamed \u{2014} {first}{rest}")
        }
        _ => "Renamed".into(),
    }
}

/// `forkSlug(sessionId)` (fork-worktree.ts:8): the first 8 ASCII
/// alphanumerics, lowercased, or `session`.
pub fn fork_slug(session_id: &str) -> String {
    let cleaned: String = session_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    if cleaned.is_empty() {
        "session".into()
    } else {
        cleaned.to_lowercase()
    }
}

/// `forkConfirmation(opts)` (fork-worktree.ts:58). `worktree` is the
/// reply's `worktree ?? null` (`None` for null / absent); its `dirty` and
/// `branch` are read as the TS reads them.
pub fn fork_confirmation(
    title: Option<&str>,
    session_id: &str,
    worktree: Option<&Value>,
    worktree_error: Option<&Value>,
) -> String {
    let name = match title.map(trim).filter(|t| !t.is_empty()) {
        Some(t) => format!("\"{t}\""),
        None => "untitled".into(),
    };
    let id8 = fork_slug(session_id);
    let Some(wt) = worktree else {
        // `worktreeError?.trim()`: a string's trim (anything else would
        // throw in the TS, into the caller's `.catch`).
        let reason = worktree_error
            .and_then(Value::as_str)
            .map(trim)
            .filter(|r| !r.is_empty());
        return match reason {
            Some(r) => format!(
                "Forked as {name} ({id8}) \u{2014} couldn't create a worktree ({r}); it shares your checkout."
            ),
            None => format!("Forked as {name} ({id8}) \u{2014} shares your checkout."),
        };
    };
    let dirty = wt.get("dirty");
    let dirty_note = match dirty {
        Some(Value::Null) => {
            " \u{2014} couldn't check for uncommitted changes, so any aren't included"
        }
        Some(d) if claudius_agent::js::truthy(d) => " \u{2014} uncommitted changes not included",
        _ => "",
    };
    let branch = to_string(wt.get("branch"));
    format!("Forked as {name} ({id8}) \u{2014} in its own worktree {branch}{dirty_note}.")
}

/// `describeReloadPluginsResult(data)` (reload-plugins.ts).
pub fn describe_reload_plugins_result(data: &Value) -> String {
    let held = data.get("held").is_some_and(claudius_agent::js::truthy);
    if !held {
        return "Plugins reloaded".into();
    }
    let impact = data.get("cache_impact");
    let len = |k: &str| -> usize {
        match impact.and_then(|i| i.get(k)) {
            Some(Value::Array(a)) => a.len(),
            Some(Value::String(s)) => s.encode_utf16().count(),
            _ => 0,
        }
    };
    let added = len("mcp_servers_added");
    let removed = len("mcp_servers_removed");
    let lsp = impact
        .and_then(|i| i.get("lsp_tool_change"))
        .and_then(Value::as_str);
    let mut parts: Vec<String> = Vec::new();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    if added > 0 {
        parts.push(format!("+{added} MCP server{}", s(added)));
    }
    if removed > 0 {
        parts.push(format!("-{removed} MCP server{}", s(removed)));
    }
    if matches!(lsp, Some("adds" | "may-add")) {
        parts.push("adds LSP tool".into());
    }
    if matches!(lsp, Some("removes" | "may-remove")) {
        parts.push("removes LSP tool".into());
    }
    let summary = if parts.is_empty() {
        String::new()
    } else {
        format!(" \u{2014} {}", parts.join(", "))
    };
    format!(
        "Reload held (would invalidate the prompt cache){summary}. Run /reload-plugins force to apply."
    )
}

// ------------------------------------------------------------- advisor

const ADVISOR_OPUS_55: &str = "claude-opus-5-5";
const ADVISOR_OPUS: &str = "claude-opus-4-8";
const ADVISOR_SONNET: &str = "claude-sonnet-5";
const ADVISOR_FABLE: &str = "claude-fable-5";
const ADVISOR_ACTIVE_SENTINEL: &str = "(active)";

/// `resolveAdvisorCommandArg(rawArg)` (advisor.ts:361).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdvisorCommand {
    OpenPicker,
    /// `None`: `/advisor off`.
    Set(Option<&'static str>),
    Invalid(String),
}

/// `normalizeAdvisorChoice(raw)` (advisor.ts:171): an exact
/// product-blessed id.
fn normalize_advisor_choice(raw: &str) -> Option<&'static str> {
    [ADVISOR_OPUS_55, ADVISOR_OPUS, ADVISOR_SONNET, ADVISOR_FABLE]
        .into_iter()
        .find(|v| *v == raw)
}

/// `advisorFamily(raw)` (advisor.ts:193).
fn advisor_family(raw: &str) -> Option<&'static str> {
    if raw.is_empty() {
        return None;
    }
    if let Some(v) = normalize_advisor_choice(raw) {
        return Some(v);
    }
    if raw == ADVISOR_ACTIVE_SENTINEL {
        return None;
    }
    let low = raw.to_lowercase();
    let lower = low.strip_prefix("claude-").unwrap_or(&low);
    if lower == "opus" {
        return Some(ADVISOR_OPUS_55);
    }
    if lower.starts_with("opus-") || lower.starts_with("opus.") {
        let major = parse_int(&lower[5..]);
        return Some(if major.is_finite() && major <= 4.0 {
            ADVISOR_OPUS
        } else {
            ADVISOR_OPUS_55
        });
    }
    let family = |f: &str| {
        lower == f || lower.starts_with(&format!("{f}-")) || lower.starts_with(&format!("{f}."))
    };
    if family("sonnet") {
        return Some(ADVISOR_SONNET);
    }
    if family("fable") {
        return Some(ADVISOR_FABLE);
    }
    None
}

/// `resolveAdvisorCommandArg(rawArg)` (advisor.ts:361).
pub fn resolve_advisor_command_arg(raw_arg: &str) -> AdvisorCommand {
    let raw = trim(raw_arg);
    if raw.is_empty() {
        return AdvisorCommand::OpenPicker;
    }
    if raw.to_lowercase() == "off" {
        return AdvisorCommand::Set(None);
    }
    match normalize_advisor_choice(raw).or_else(|| advisor_family(raw)) {
        Some(c) => AdvisorCommand::Set(Some(c)),
        None => AdvisorCommand::Invalid(raw.to_owned()),
    }
}

/// `badgeAdvisorLabel(raw)` (advisor.ts:319): a known id's short label,
/// else the id without `claude-` and a `-YYYYMMDD` tail, cut to 14 UTF-16
/// units and `…` past 16.
pub fn badge_advisor_label(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let known = match raw {
        ADVISOR_ACTIVE_SENTINEL => Some("on"),
        ADVISOR_OPUS_55 => Some("opus 5.5"),
        ADVISOR_OPUS => Some("opus 4.8"),
        ADVISOR_SONNET => Some("sonnet"),
        ADVISOR_FABLE => Some("fable"),
        _ => None,
    };
    if let Some(k) = known {
        return Some(k.into());
    }
    let mut short = raw.strip_prefix("claude-").unwrap_or(raw);
    let b = short.as_bytes();
    if b.len() >= 9 && b[b.len() - 9] == b'-' && b[b.len() - 8..].iter().all(u8::is_ascii_digit) {
        short = &short[..short.len() - 9];
    }
    let units: Vec<u16> = short.encode_utf16().collect();
    Some(if units.len() > 16 {
        format!("{}\u{2026}", String::from_utf16_lossy(&units[..14]))
    } else {
        short.to_owned()
    })
}

/// `cmd.handler !== "sdk" && !cmd.forwardsArgsToSdk`
/// (ChatSurface.tsx:1987): a command Claudius answers `--help` for.
pub fn answers_own_help(cmd: &SlashCommand) -> bool {
    cmd.handler != Handler::Sdk && !cmd.forwards_args_to_sdk
}
