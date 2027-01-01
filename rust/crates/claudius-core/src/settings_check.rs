//! What Claude Code's settings reader accepts, for the values that decide
//! whether it uses a settings file at all. From its parser in SDK 0.3.358;
//! `tests/fixtures/settings_check.json` holds the parser's own answers.
//!
//! The routes check what a save changes ([`introduced`]), and Doctor reads
//! the files as they are ([`problems`]). Keys it doesn't know pass.

use serde_json::{Map, Value, json};

use crate::js_string;

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.;

/// A value in a settings file that Claude Code doesn't read.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    /// `permissions.defaultMode`, `hooks.PreToolUse.0.hooks.1`.
    pub path: String,
    /// "must be true or false".
    pub reason: String,
    value: Value,
}

impl Problem {
    /// "cleanupPeriodDays must be a whole number of 1 or more".
    pub fn message(&self) -> String {
        format!("{} {}", self.path, self.reason)
    }
}

enum Want {
    Text,
    /// Text (empty: only when told so), or a list of texts.
    TextOrTexts(bool),
    Flag,
    /// `true`, `false` or `null`.
    FlagOrNull,
    FlagOrGroup,
    FlagOrList,
    /// `true`, `false`, `null` or "disable".
    FlagOrDisable,
    OneOf(&'static [&'static str]),
    /// One of these, or `null`.
    OneOfOrNull(&'static [&'static str]),
    /// A whole number of at least this much.
    Whole(f64),
    /// From 0 to 1; `false`: not 0 itself.
    Share(bool),
    Number,
    Texts,
    Numbers,
    List,
    /// A list of groups (`true`: or `null`).
    Groups(bool),
    Group,
    /// A group whose every value is this.
    Each(&'static Want),
}
use Want::{
    Each, Flag, FlagOrDisable, FlagOrGroup, FlagOrList, FlagOrNull, Group, Groups, List, Number,
    Numbers, OneOf, OneOfOrNull, Share, Text, TextOrTexts, Texts, Whole,
};

impl Want {
    fn takes(&self, v: &Value) -> bool {
        let all = |f: fn(&Value) -> bool| v.as_array().is_some_and(|a| a.iter().all(f));
        match self {
            Text => v.is_string(),
            TextOrTexts(empty) => {
                v.as_str().is_some_and(|s| *empty || !s.is_empty()) || all(Value::is_string)
            }
            Flag => v.is_boolean(),
            FlagOrNull => v.is_boolean() || v.is_null(),
            FlagOrDisable => v.is_boolean() || v.is_null() || v == "disable",
            FlagOrGroup => v.is_boolean() || v.is_object(),
            FlagOrList => v.is_boolean() || v.is_array(),
            OneOf(names) => v.as_str().is_some_and(|s| names.contains(&s)),
            OneOfOrNull(names) => v.is_null() || v.as_str().is_some_and(|s| names.contains(&s)),
            Whole(min) => v
                .as_f64()
                .is_some_and(|n| n.fract() == 0. && n >= *min && n <= MAX_SAFE_INTEGER),
            Share(zero) => v
                .as_f64()
                .is_some_and(|n| (n > 0. || (*zero && n == 0.)) && n <= 1.),
            Number => v.is_number(),
            Texts => all(Value::is_string),
            Numbers => all(Value::is_number),
            List => v.is_array(),
            Groups(null) => (*null && v.is_null()) || all(Value::is_object),
            Group => v.is_object(),
            Each(want) => v
                .as_object()
                .is_some_and(|m| m.values().all(|v| want.takes(v))),
        }
    }

    fn says(&self) -> String {
        match self {
            Text => "must be text".into(),
            TextOrTexts(_) => "must be text or a list of texts".into(),
            Flag | FlagOrNull => "must be true or false".into(),
            FlagOrDisable => "must be true, false or \"disable\"".into(),
            FlagOrList => "must be true, false or a list".into(),
            FlagOrGroup => "must be true, false or a group of settings".into(),
            OneOf(names) | OneOfOrNull(names) => format!("must be one of: {}", names.join(", ")),
            Whole(min) => format!("must be a whole number of {min} or more"),
            Share(true) => "must be a number from 0 to 1".into(),
            Share(false) => "must be a number above 0, up to 1".into(),
            Number => "must be a number".into(),
            Texts => "must be a list of texts".into(),
            Numbers => "must be a list of numbers".into(),
            List => "must be a list".into(),
            Groups(_) => "must be a list of groups".into(),
            Each(want) => format!("must be a group where each value {}", want.says()),
            Group => "must be a group of settings".into(),
        }
    }
}

/// Each row: what the dotted paths must hold.
const RULES: &[(Want, &str)] = &[
    (
        Text,
        "$schema advisorModel agent apiKeyHelper attributionProject autoMemoryDirectory \
         awsAuthRefresh awsCredentialExport claudeMd customHeadersHelper downloadsMirrorUrl \
         gcpAuthRefresh language minimumVersion model otelHeadersHelper outputStyle \
         plansDirectory pluginTrustMessage processWrapper proxyAuthHelper prUrlTemplate \
         requiredMaximumVersion requiredMinimumVersion timeFormat timeZone \
         remote.defaultEnvironmentId",
    ),
    (TextOrTexts(true), "forceLoginOrgUUID"),
    (
        TextOrTexts(false),
        "disabledMcpjsonServers enabledMcpjsonServers",
    ),
    (
        FlagOrNull,
        "allowManagedHooksOnly allowManagedMcpServersOnly allowManagedPermissionRulesOnly \
         autoContinueAtUsageLimit autoUploadSessions channelsEnabled disableAgentView \
         disableArtifact disableBundledSkills disableClaudeAiConnectors \
         disableCommandPluginSources disableRemoteControl disableSideloadFlags \
         disableSkillShellExecution disableWindowsBashCommandSplit disableWorkflows \
         enableAllProjectMcpServers enableArtifact enableWorkflows enforceAvailableModels \
         fastModePerSessionOptIn fileCheckpointingEnabled isolatePeerMachines \
         remoteControlAtStartup skipAutoPermissionPrompt skipDangerousModePermissionPrompt \
         skipWebFetchPreflight syncClaudeAiPlugins syncClaudeAiSkills useAutoModeDuringPlan",
    ),
    (
        Flag,
        "agentPushNotifEnabled allowAllClaudeAiMcps allowClaudeInChromeWithManagedMcp \
         allowNestedModelAccessUnderForceLogin alwaysThinkingEnabled autoCompactEnabled \
         autoDreamEnabled autoMemoryEnabled autoScrollEnabled bashEditDiffEnabled \
         disableAllHooks disableReplyCheck emojiCompletionEnabled fastMode \
         forceRemoteSettingsRefresh idleCompaction includeCoAuthoredBy includeGitInstructions \
         inputNeededNotifEnabled precomputeCompactionEnabled prefersReducedMotion \
         promptSuggestionEnabled respectGitignore respondToBashCommands \
         showClearContextOnPlanAccept showMessageTimestamps showThinkingSummaries \
         showTurnDuration spinnerTipsEnabled switchModelsOnFlag syntaxHighlightingDisabled \
         terminalProgressBarEnabled terminalTitleFromRename todoFeatureEnabled verbose \
         voiceEnabled wheelScrollAccelerationEnabled workflowKeywordTriggerEnabled \
         wslInheritsWindowsSettings permissions.blockReadsOutsideWorkingDirectories \
         permissions.blockWritesOutsideWorkingDirectories permissions.denyInsteadOfPrompting \
         permissions.webFetchAllowRulesSkipAsk sandbox.enabled sandbox.failIfUnavailable \
         sandbox.autoAllowBashIfSandboxed sandbox.allowUnsandboxedCommands \
         sandbox.network.strictAllowlist sandbox.network.allowManagedDomainsOnly \
         sandbox.network.allowAllUnixSockets sandbox.network.allowLocalBinding \
         sandbox.filesystem.allowManagedReadPathsOnly sandbox.filesystem.disabled \
         sandbox.credentials.allowPlaintextInject sandbox.enableWeakerNestedSandbox \
         sandbox.allowNestedUserNamespaces sandbox.allowNewRepositories \
         sandbox.enableWeakerNetworkIsolation sandbox.allowAppleEvents \
         sandbox.allowManagedExcludedCommandsOnly voice.enabled voice.autoSubmit \
         autoMode.classifyAllShell",
    ),
    (FlagOrGroup, "attribution"),
    (OneOfOrNull(&["disable"]), "disableAutoMode"),
    (FlagOrDisable, "disableDeepLinkRegistration"),
    (OneOfOrNull(&["notify", "quiet", "off"]), "feedbackDrafts"),
    (
        OneOf(&["disable"]),
        "permissions.disableBypassPermissionsMode permissions.disableAutoMode",
    ),
    (
        OneOf(&[
            "acceptEdits",
            "auto",
            "bypassPermissions",
            "default",
            "dontAsk",
            "plan",
        ]),
        "permissions.defaultMode",
    ),
    (OneOf(&["latest", "stable", "rc"]), "autoUpdatesChannel"),
    (OneOf(&["transient", "ask"]), "daemonColdStart"),
    (OneOf(&["bash", "powershell"]), "defaultShell"),
    (OneOf(&["chat", "transcript"]), "defaultView"),
    (
        OneOf(&["first-wins", "merge"]),
        "managedSourcesBehavior parentSettingsBehavior",
    ),
    (OneOf(&["default", "fullscreen"]), "tui"),
    (
        OneOf(&["unrestricted", "small", "medium", "large"]),
        "workflowSizeGuideline",
    ),
    (OneOf(&["fresh", "head"]), "worktree.baseRef"),
    (OneOf(&["hold", "tap"]), "voice.mode"),
    (OneOf(&["standard", "none"]), "sandbox.credentials.preset"),
    (Whole(1.), "cleanupPeriodDays skillListingMaxDescChars"),
    (Whole(0.), "desktopSessionCleanupPeriodDays"),
    (Share(true), "feedbackSurveyRate"),
    (Share(false), "skillListingBudgetFraction"),
    (
        Number,
        "sandbox.network.httpProxyPort sandbox.network.socksProxyPort",
    ),
    (
        Texts,
        "allowedHttpHookUrls availableModels claudeMdExcludes companyAnnouncements fallbackModel \
         httpHookAllowedEnvVars pluginSuggestionMarketplaces permissions.additionalDirectories \
         worktree.symlinkDirectories worktree.sparsePaths sandbox.network.allowedDomains \
         sandbox.network.deniedDomains sandbox.network.trustGitOverSsh \
         sandbox.network.allowUnixSockets sandbox.network.allowMachLookup \
         sandbox.filesystem.allowWrite sandbox.filesystem.denyWrite \
         sandbox.filesystem.denyRead sandbox.filesystem.allowRead sandbox.excludedCommands \
         autoMode.allow autoMode.soft_deny autoMode.hard_deny autoMode.environment",
    ),
    (Numbers, "sandbox.network.allowLocalPorts"),
    (
        List,
        "permissions.allow permissions.deny permissions.ask sandbox.network.ask \
         sandbox.network.deny",
    ),
    (
        Groups(true),
        "allowedMarketplaces blockedMarketplaces strictKnownMarketplaces",
    ),
    (
        Groups(false),
        "allowedChannelPlugins sshConfigs sandbox.credentials.files sandbox.credentials.envVars \
         sandbox.credentials.awsPairs",
    ),
    (Each(&FlagOrList), "enabledPlugins"),
    (Each(&Group), "pluginConfigs"),
    (Each(&List), "sandbox.ignoreViolations"),
    (Each(&Text), "modelOverrides"),
    (
        Each(&OneOf(&["on", "name-only", "user-invocable-only", "off"])),
        "skillOverrides",
    ),
    (
        Group,
        "autoMode env permissions remote sandbox voice worktree statusLine fileSuggestion spinnerVerbs sandbox.network \
         sandbox.network.tlsTerminate sandbox.filesystem sandbox.credentials \
         sandbox.ripgrep",
    ),
];

/// The hook events whose invalid hooks cost the whole file; elsewhere only
/// the hook isn't used.
const GUARD_EVENTS: [&str; 3] = ["PreToolUse", "PermissionRequest", "PreSkillShellCommand"];

fn at<'a>(settings: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let mut parts = path.split('.');
    let first = settings.get(parts.next()?)?;
    parts.try_fold(first, |v, k| v.as_object()?.get(k))
}

/// The values for which Claude Code doesn't use the file they are in.
pub fn problems(settings: &Map<String, Value>) -> Vec<Problem> {
    let mut out = Vec::new();
    for (want, paths) in RULES {
        for path in paths.split_ascii_whitespace() {
            if let Some(v) = at(settings, path)
                && !want.takes(v)
            {
                out.push(Problem {
                    path: path.into(),
                    reason: want.says(),
                    value: v.clone(),
                });
            }
        }
    }
    for path in ["statusLine", "fileSuggestion"] {
        let Some(v) = at(settings, path).filter(|v| v.is_object()) else {
            continue;
        };
        if v["type"] != "command" || !v["command"].is_string() {
            out.push(Problem {
                path: path.into(),
                reason: "needs \"type\": \"command\" and a command".into(),
                value: v.clone(),
            });
        }
    }
    for event in GUARD_EVENTS {
        let groups = at(settings, "hooks").and_then(|h| h.as_object()?.get(event));
        let Some(groups) = groups.filter(|g| !g.is_null()) else {
            continue;
        };
        let mut push = |path: String, reason: &str, v: &Value| {
            out.push(Problem {
                path,
                reason: reason.into(),
                value: v.clone(),
            });
        };
        let base = format!("hooks.{event}");
        let Some(list) = groups.as_array() else {
            push(base, "must be a list", groups);
            continue;
        };
        for (i, group) in list.iter().enumerate() {
            if let Some(reason) = group_problem(group) {
                push(format!("{base}.{i}"), &reason, group);
                continue;
            }
            let hooks = group["hooks"].as_array().into_iter().flatten();
            for (j, hook) in hooks.enumerate() {
                if let Some(reason) = hook_problem(hook) {
                    push(format!("{base}.{i}.hooks.{j}"), &reason, hook);
                }
            }
        }
    }
    out
}

fn group_problem(group: &Value) -> Option<String> {
    let Some(g) = group.as_object() else {
        return Some("must be a group with a list of hooks".into());
    };
    if g.get("matcher").is_some_and(|m| !m.is_string()) {
        return Some("needs text as its matcher".into());
    }
    if !g.get("hooks").is_some_and(Value::is_array) {
        return Some("needs a list of hooks".into());
    }
    None
}

/// Why Claude Code doesn't read this hook (on any event), `None` when it
/// does.
pub fn hook_problem(hook: &Value) -> Option<String> {
    let Some(h) = hook.as_object() else {
        return Some("must be a hook".into());
    };
    let ty = h.get("type").and_then(Value::as_str).unwrap_or_default();
    let needed: &[&str] = match ty {
        "command" => &["command"],
        "http" => &["url"],
        "prompt" | "agent" => &["prompt"],
        "mcp_tool" => &["server", "tool"],
        _ => return Some("needs a type: command, http, prompt, agent or mcp_tool".into()),
    };
    if let Some(k) = needed
        .iter()
        .find(|k| !h.get(**k).is_some_and(Value::is_string))
    {
        return Some(format!("({ty}) needs a {k}"));
    }
    if ty == "http" && url::Url::parse(h["url"].as_str().unwrap_or_default()).is_err() {
        return Some("(http) needs a full URL, such as https://example.com/hook".into());
    }
    if h.get("timeout")
        .is_some_and(|t| !t.as_f64().is_some_and(|n| n > 0.))
    {
        return Some(format!("({ty}) needs a timeout above 0 seconds"));
    }
    let wrong = |keys: &[&str], ok: fn(&Value) -> bool| {
        keys.iter()
            .find(|k| h.get(**k).is_some_and(|v| !ok(v)))
            .map(|k| (*k).to_owned())
    };
    let texts = |v: &Value| v.as_array().is_some_and(|a| a.iter().all(Value::is_string));
    let bad = wrong(&["statusMessage", "if"], Value::is_string)
        .map(|k| (k, "text"))
        .or_else(|| wrong(&["once"], Value::is_boolean).map(|k| (k, "true or false")))
        .or_else(|| match ty {
            "command" => wrong(&["async", "asyncRewake"], Value::is_boolean)
                .map(|k| (k, "true or false"))
                .or_else(|| wrong(&["args"], texts).map(|k| (k, "a list of texts")))
                .or_else(|| {
                    wrong(&["shell"], |v| v == "bash" || v == "powershell")
                        .map(|k| (k, "bash or powershell"))
                }),
            "http" => wrong(&["allowedEnvVars"], texts)
                .map(|k| (k, "a list of texts"))
                .or_else(|| {
                    wrong(&["headers"], |v| {
                        v.as_object()
                            .is_some_and(|m| m.values().all(Value::is_string))
                    })
                    .map(|k| (k, "names with a text each"))
                }),
            "prompt" | "agent" => wrong(&["model"], Value::is_string).map(|k| (k, "text")),
            _ => wrong(&["input"], Value::is_object).map(|k| (k, "a group of values")),
        });
    bad.map(|(k, what)| format!("({ty}) needs {what} as its {k}"))
}

/// The problems a save brings in: those of `next` that `current` doesn't
/// have with the same value. What was already there never stops a save.
pub fn introduced(current: &Map<String, Value>, next: &Map<String, Value>) -> Vec<Problem> {
    let had = problems(current);
    // A hook that only moved is still the same hook.
    let same = |a: &Problem, b: &Problem| {
        a.value == b.value
            && (a.path == b.path || a.path.starts_with("hooks.") == b.path.starts_with("hooks."))
    };
    problems(next)
        .into_iter()
        .filter(|p| !had.iter().any(|h| same(h, p)))
        .collect()
}

/// Takes out of `next` the values that keep Claude Code from reading the file
/// and that `current` doesn't have: the file's own value comes back, or none.
/// Answers what was taken out ([`Problem::message`]).
pub fn leave_out(current: &Map<String, Value>, next: &mut Map<String, Value>) -> Vec<String> {
    let mut out = Vec::new();
    // One at a time: what goes from a list moves the rest of it.
    while let Some(problem) = introduced(current, next).into_iter().next() {
        if !take_out(current, next, &problem.path) {
            // The whole setting, then.
            let key = problem.path.split('.').next().unwrap_or_default();
            if !put_back(next, key, current.get(key).cloned()) {
                break;
            }
        }
        out.push(problem.message());
    }
    out
}

fn take_out(current: &Map<String, Value>, next: &mut Map<String, Value>, path: &str) -> bool {
    let parts: Vec<&str> = path.split('.').collect();
    let Some((last, parents)) = parts.split_last() else {
        return false;
    };
    let old = at(current, path)
        .filter(|v| at(next, path) != Some(v))
        .cloned();
    let Some((first, rest)) = parents.split_first() else {
        return put_back(next, last, old);
    };
    let Some(mut list) = next.get_mut(*first) else {
        return false;
    };
    for key in rest {
        let inner = match list {
            Value::Object(m) => m.get_mut(*key),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get_mut(i)),
            _ => None,
        };
        let Some(inner) = inner else { return false };
        list = inner;
    }
    match list {
        Value::Object(m) => put_back(m, last, old),
        Value::Array(a) => match last.parse::<usize>() {
            Ok(i) if i < a.len() => {
                a.remove(i);
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn put_back(m: &mut Map<String, Value>, key: &str, old: Option<Value>) -> bool {
    match old {
        Some(old) => m.insert(key.to_owned(), old).is_some(),
        None => m.shift_remove(key).is_some(),
    }
}

/// What a route answers for [`introduced`] problems.
pub fn refusal(found: &[Problem]) -> Option<String> {
    let first = found.first()?;
    Some(format!(
        "Not saved: {}. Claude Code wouldn't read this settings file.",
        first.message()
    ))
}

/// A settings file's text that Claude Code doesn't use, and why: `None` for
/// one it does, and for a blank one.
pub fn file_problem(text: &str) -> Option<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return None;
    }
    let map = match js_string::parse(text) {
        Ok(Value::Object(m)) => m,
        Ok(_) => return Some("must be a JSON object".into()),
        // Only where: the parser's text can quote what the file holds.
        Err(_) => {
            let at = serde_json::from_str::<serde::de::IgnoredAny>(text).err();
            return Some(match at {
                Some(e) => format!(
                    "isn't valid JSON (line {}, column {})",
                    e.line(),
                    e.column()
                ),
                None => "isn't valid JSON".into(),
            });
        }
    };
    let found = problems(&map);
    let first = found.first()?;
    Some(match found.len() {
        1 => first.message(),
        n => format!("{} (and {} more)", first.message(), n - 1),
    })
}

/// A chat's notice for the `errors` of Claude Code's `get_settings` reply:
/// each file once, with its first reason. `None` when it read them all.
pub fn notice(response: &Value) -> Option<String> {
    let errors = response.get("errors")?.as_array()?;
    let mut files: Vec<(&str, String)> = Vec::new();
    for e in errors {
        let text = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
        let (file, path, message) = (text("file"), text("path"), text("message"));
        if files.iter().any(|(f, _)| *f == file) {
            continue;
        }
        let why = if path.is_empty() {
            message.to_owned()
        } else {
            format!("{path}: {message}")
        };
        files.push((file, why));
    }
    if files.is_empty() {
        return None;
    }
    let lines: Vec<String> = files
        .iter()
        .map(|(file, why)| {
            let file = if file.is_empty() {
                "a settings file"
            } else {
                file
            };
            format!("Claude Code found a problem in {file}: {why}")
        })
        .collect();
    Some(lines.join("\n"))
}

/// [`notice`] as the message a chat shows.
pub fn notice_message(session_id: &str, text: &str) -> Value {
    json!({
        "type": "system",
        "subtype": "informational",
        "level": "warning",
        "content": format!("{text}\nDoctor lists the settings files that aren't used."),
        "uuid": uuid::Uuid::new_v4().to_string(),
        "session_id": session_id,
    })
}
