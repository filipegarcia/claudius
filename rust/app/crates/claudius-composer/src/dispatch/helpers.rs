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
//! `badgeAdvisorLabel`), and `lib/shared/goal-dispatch.ts` (`goalTextOf`,
//! `goalCommandWithImages`).
//!
//! Each pattern is matched by hand (JS `\s` is [`is_js_space`]), except
//! `SLASH_COMMAND_HEAD`'s Unicode classes, a fixed pattern
//! (`lib/shared/slash-path-arg.ts`'s `normalizePathArg` is here too).

use std::sync::LazyLock;

use claudius_agent::js::{to_string, trim};
use claudius_client::shared::{
    ADVISOR_ACTIVE_SENTINEL, ADVISOR_FABLE_VALUE, ADVISOR_OPUS_55_VALUE, ADVISOR_OPUS_VALUE,
    ADVISOR_SONNET_VALUE, advisor_family, normalize_advisor_choice,
};
use claudius_core::js_string::decode_uri_component;
use regex::Regex;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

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

/// `SLASH_COMMAND_HEAD` (slash-commands.ts:374, CC 2.1.352): letters and
/// digits in any script, then combining marks too (an NFD-stored name).
static SLASH_COMMAND_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}][\p{L}\p{N}\p{M}:_-]*$").expect("a fixed pattern"));

/// `isSlashCommandHead(head)` (slash-commands.ts:400):
/// `/^[\p{L}\p{N}][\p{L}\p{N}\p{M}:_-]*$/u`. Paths and flags (`/usr/bin`,
/// `/--x`) still fail.
pub fn is_slash_command_head(head: &str) -> bool {
    SLASH_COMMAND_HEAD.is_match(head)
}

/// `findListedSlashCommand(listed, head)` (slash-commands.ts:392, CC
/// 2.1.352): the SDK-listed name `head` is when the two differ only in
/// Unicode composition (an NFD-stored `café` typed NFC). Case-sensitive.
pub fn find_listed_slash_command<'a>(listed: &'a [String], head: &str) -> Option<&'a str> {
    let want: String = head.nfc().collect();
    listed
        .iter()
        .find(|n| n.nfc().eq(want.chars()))
        .map(String::as_str)
}

/// `isMcpPromptHead(head)` (slash-commands.ts:420, CC 2.1.336):
/// `mcp__<server>__<prompt>`, both parts non-empty, and a command head.
pub fn is_mcp_prompt_head(head: &str) -> bool {
    let Some(rest) = head.strip_prefix("mcp__") else {
        return false;
    };
    if !is_slash_command_head(head) {
        return false;
    }
    rest.find("__")
        .is_some_and(|sep| sep > 0 && sep + 2 < rest.len())
}

/// The private `REGISTRY_ALIASES` (slash-commands.ts:319): the registry's
/// aliases that are no row's primary name.
fn is_registry_alias(name: &str) -> bool {
    SLASH_COMMANDS.iter().any(|c| c.aliases.contains(&name))
        && !SLASH_COMMANDS.iter().any(|c| c.name == name)
}

/// The private `onlyUnmarkedRowsNamed(name, sdkCommands)`
/// (slash-commands.ts:324): an unmarked SDK row of that name and no
/// `builtin: true` one.
fn only_unmarked_rows_named(name: &str, sdk_commands: &[SdkCommand]) -> bool {
    let mut has_unmarked = false;
    for c in sdk_commands.iter().filter(|c| c.name == name) {
        if c.builtin == Value::Bool(true) {
            return false;
        }
        has_unmarked = true;
    }
    has_unmarked
}

/// `userCommandOwnsAlias(head, sdkCommands)` (slash-commands.ts:350, CC
/// 2.1.346): `head` is one of the registry's aliases (`new`, `reset`,
/// `bug`, ...), never a primary name, and the SDK lists the user's own
/// command of that name, so a typed `/new` runs theirs.
pub fn user_command_owns_alias(head: &str, sdk_commands: Option<&[SdkCommand]>) -> bool {
    match sdk_commands {
        Some(sdk) if is_registry_alias(head) => only_unmarked_rows_named(head, sdk),
        _ => false,
    }
}

/// `normalizePathArg(raw)` (lib/shared/slash-path-arg.ts, CC 2.1.339): a
/// path-taking command's argument as a shell or a drop would write it. One
/// pair of surrounding quotes, the composer's `@<path>` drop token, shell
/// backslash escapes (outside single quotes, on POSIX-looking paths) and a
/// `file://` URL (its pathname, percent-decoded).
pub fn normalize_path_arg(raw: &str) -> String {
    let mut s = trim(raw);
    // The drop token: `@/path` or `@"/a b"`.
    if s.starts_with('@') && s.chars().nth(1).is_some() {
        s = &s[1..];
    }
    let mut single_quoted = false;
    if s.chars().nth(1).is_some() {
        let q = s.as_bytes()[0];
        if (q == b'"' || q == b'\'') && s.as_bytes()[s.len() - 1] == q {
            single_quoted = q == b'\'';
            s = &s[1..s.len() - 1];
        }
    }
    if s.get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("file://"))
    {
        // `new URL(s)`, then `decodeURIComponent(url.pathname)`; a throw
        // from either keeps `s`.
        let Some(path) = url::Url::parse(s)
            .ok()
            .and_then(|u| decode_uri_component(u.path()))
        else {
            return s.to_owned();
        };
        // `file:///C:/x` is `C:/x` (a Windows-style URL).
        let b = path.as_bytes();
        if b.len() >= 4
            && b[0] == b'/'
            && b[1].is_ascii_alphabetic()
            && b[2] == b':'
            && b[3] == b'/'
        {
            return path[1..].to_owned();
        }
        return path;
    }
    let b = s.as_bytes();
    let windows_drive =
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    if !single_quoted && !windows_drive && !s.starts_with("\\\\") {
        // `s.replace(/\\(.)/g, "$1")`: `.` is any character but a line
        // terminator.
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            match chars.peek() {
                Some(&next)
                    if c == '\\' && !matches!(next, '\n' | '\r' | '\u{2028}' | '\u{2029}') =>
                {
                    out.push(next);
                    chars.next();
                }
                _ => out.push(c),
            }
        }
        return out;
    }
    s.to_owned()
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

/// The length of an `[Image #N]` attachment token at byte `at` of `s`, if
/// one starts there (`\[Image #\d+\]`, ASCII digits).
fn image_token_len(s: &[u8], at: usize) -> Option<usize> {
    const OPEN: &[u8] = b"[Image #";
    let rest = s.get(at..)?;
    if !rest.starts_with(OPEN) {
        return None;
    }
    let digits = rest[OPEN.len()..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits == 0 || rest.get(OPEN.len() + digits) != Some(&b']') {
        return None;
    }
    Some(OPEN.len() + digits + 1)
}

/// `goalTextOf(text)` (goal-dispatch.ts:22, CC 2.1.354): the text with
/// every `[Image #N]` token removed along with the one space before it
/// (`/ ?\[Image #\d+\]/g`), then trimmed.
pub fn goal_text_of(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut last) = (0, 0);
    while i < b.len() {
        let spaced = if b[i] == b' ' {
            image_token_len(b, i + 1).map(|n| n + 1)
        } else {
            None
        };
        match spaced.or_else(|| image_token_len(b, i)) {
            Some(n) => {
                out.push_str(&text[last..i]);
                i += n;
                last = i;
            }
            None => i += 1,
        }
    }
    out.push_str(&text[last..]);
    trim(&out).to_owned()
}

/// `LEADING_IMAGE_TOKENS_RE` (goal-dispatch.ts:27): the bytes of the
/// leading `[Image #N]` tokens (each with the spaces and tabs after it).
fn leading_image_tokens(s: &str) -> usize {
    let b = s.as_bytes();
    let mut i = 0;
    while let Some(n) = image_token_len(b, i) {
        i += n;
        while matches!(b.get(i), Some(b' ' | b'\t')) {
            i += 1;
        }
    }
    i
}

/// `GoalWithImages` (goal-dispatch.ts:29).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalWithImages {
    /// The objective to record (attachment tokens stripped).
    pub goal_text: String,
    /// What to send to Claude alongside the images (tokens kept).
    pub send_text: String,
}

/// `goalCommandWithImages(text, imageCount, userOwnsHead)`
/// (goal-dispatch.ts:53, CC 2.1.354): a submit carrying images that is
/// `/goal <objective>` (or `/objective`), which sets the goal and starts
/// Claude with the images. `None` leaves it a plain send: no images, not
/// the goal command (or a user command owns the head), or no objective
/// (`clear`, `--help`, only tokens). Leading `[Image #N]` tokens (an image
/// pasted before `/goal` was typed) are carried into the sent text.
pub fn goal_command_with_images(
    text: &str,
    image_count: usize,
    user_owns_head: impl Fn(&str) -> bool,
) -> Option<GoalWithImages> {
    if image_count == 0 {
        return None;
    }
    let trimmed = trim(text);
    let (lead, rest) = trimmed.split_at(leading_image_tokens(trimmed));
    let after = rest.strip_prefix('/')?;
    let head = first_token(after);
    if head.is_empty() || !is_slash_command_head(head) || user_owns_head(head) {
        return None;
    }
    if find_slash_command(head)?.id != "goal" {
        return None;
    }
    let args = trim(&after[head.len()..]);
    let send_text = trim(&format!("{lead}{args}")).to_owned();
    let goal_text = goal_text_of(&send_text);
    if goal_text.is_empty() || is_goal_clear(&goal_text) || is_help_request(&goal_text) {
        return None;
    }
    Some(GoalWithImages {
        goal_text,
        send_text,
    })
}

/// `GoalSubmitPlan` (goal-dispatch.ts:75): what a goal-banner composer
/// submit does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalSubmitPlan {
    /// Nothing to do.
    None,
    /// Images with no objective text: send them, leave the goal untouched.
    SendOnly,
    /// Record `goal_text` as the goal and start Claude on the submit.
    SetGoal { goal_text: String },
}

/// `planGoalSubmit(text, imageCount)` (goal-dispatch.ts:88, CC 2.1.354): an
/// image-only submit (no text, or only `[Image #N]` tokens) sends the
/// images instead of `setGoal("")`, which clears the goal. Without images
/// the goal is the text as typed, trimmed (the native goal editor attaches
/// none: claudius-panels' `goal_submit_text`).
pub fn plan_goal_submit(text: &str, image_count: usize) -> GoalSubmitPlan {
    let goal_text = if image_count > 0 {
        goal_text_of(text)
    } else {
        trim(text).to_owned()
    };
    if !goal_text.is_empty() {
        GoalSubmitPlan::SetGoal { goal_text }
    } else if image_count > 0 {
        GoalSubmitPlan::SendOnly
    } else {
        GoalSubmitPlan::None
    }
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

/// `resolveAdvisorCommandArg(rawArg)` (advisor.ts:361).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdvisorCommand {
    OpenPicker,
    /// `None`: `/advisor off`.
    Set(Option<&'static str>),
    Invalid(String),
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
    match normalize_advisor_choice(raw).or_else(|| advisor_family(Some(raw))) {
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
        ADVISOR_OPUS_55_VALUE => Some("opus 5.5"),
        ADVISOR_OPUS_VALUE => Some("opus 4.8"),
        ADVISOR_SONNET_VALUE => Some("sonnet"),
        ADVISOR_FABLE_VALUE => Some("fable"),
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
