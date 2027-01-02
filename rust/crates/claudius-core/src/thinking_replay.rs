//! `lib/server/thinking-replay-recovery.ts`: detecting the API 400 for a
//! modified `thinking` / `redacted_thinking` block and planning the in-place
//! rewind that gets a wedged session past it.
//!
//! Once a streamed turn that mixes adaptive thinking with parallel or server
//! tool calls is reassembled wrongly, it sits at the conversation tail and
//! every later prompt replays it into the same 400. The session drops that
//! turn by resuming at the assistant message before the prompt that started
//! it, then re-sends the prompt.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::reminders::as_content;
use crate::user_prompt::extract_user_prompt_text;

/// `isThinkingReplayErrorText`: the stable wording of the 400, not its
/// `messages.N.content.M` prefix.
pub fn is_thinking_replay_error_text(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("thinking")
        && t.contains("cannot be modified")
        && (t.contains("redacted_thinking") || t.contains("latest assistant message"))
}

/// `extractMessageText`: a string `content` as is, else the concatenated
/// text of its `text` blocks; `""` for anything else.
pub fn extract_message_text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect(),
        _ => String::new(),
    }
}

/// `thinkingReplayErrorFrom`: the error text when an `assistant` record is
/// the synthetic "API Error: …" message carrying the 400.
pub fn thinking_replay_error_from(sdk_message: &Value) -> Option<String> {
    if sdk_message.get("type").and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    let text = sdk_message
        .get("message")
        .map(extract_message_text)
        .unwrap_or_default();
    // TS also requires `text` non-empty, which the wording test implies.
    is_thinking_replay_error_text(&text).then_some(text)
}

/// `ThinkingReplayRecoveryPlan`.
#[derive(Clone, Debug, PartialEq)]
pub struct RecoveryPlan {
    /// The assistant uuid to resume at (`resumeSessionAt`): everything after
    /// it, the poisoned turn included, is dropped.
    pub resume_at: String,
    /// The prompt that started the poisoned turn, to re-send.
    pub replay_prompt: String,
    /// That prompt's `uuid`, as the record has it.
    pub replay_prompt_uuid: Option<Value>,
    /// Short labels (`Edit src/a.ts`, `Bash: npm test`) for every tool call
    /// the dropped turn made that could have changed something (CC 2.1.349;
    /// [`READ_ONLY_TOOLS`] are left out). Empty when there was none.
    pub dropped_tool_uses: Vec<String>,
}

/// Longest label kept per dropped tool call (commands can be very long).
const TOOL_LABEL_MAX: usize = 120;
/// Most dropped tool calls listed by name before collapsing to "+N more".
const TOOL_LIST_MAX: usize = 12;

/// `READ_ONLY_TOOLS`: their calls can't have changed anything, so they're
/// left out of the "may have already run" list. Otherwise a turn that
/// explores first and edits last fills the cap with reads and hides the edit.
const READ_ONLY_TOOLS: [&str; 17] = [
    "Read",
    "Grep",
    "Glob",
    "LS",
    "NotebookRead",
    "WebSearch",
    "web_search",
    "WebFetch",
    "web_fetch",
    "TodoWrite",
    "TaskList",
    "TaskGet",
    "TaskOutput",
    "BashOutput",
    "ToolSearch",
    "ListMcpResourcesTool",
    "ReadMcpResourceTool",
];

/// `/<\/?system-reminder>/gi`. Only ASCII folds, as in a JS regex without the
/// `u` flag (Unicode folding would also take U+017F for an `s`).
static REMINDER_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)</?system-reminder>").unwrap());

/// One line of at most `max` UTF-16 units. A literal reminder tag is dropped
/// first, and what that leaves is text of the `<system-reminder>` block the
/// label is embedded in ([`as_content`], GF175).
fn clip(s: &str, max: usize) -> String {
    let s = REMINDER_TAG.replace_all(s, "");
    let s = as_content(&s);
    let mut one = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if claudius_agent::js::is_whitespace(c) {
            if !one.is_empty() && !in_space {
                one.push(' ');
            }
            in_space = true;
        } else {
            one.push(c);
            in_space = false;
        }
    }
    if one.ends_with(' ') {
        one.pop();
    }
    let units = crate::js_string::units(&one);
    if units.len() > max {
        format!(
            "{}\u{2026}",
            crate::js_string::from_units(&units[..max - 1])
        )
    } else {
        one
    }
}

/// `describeToolUse(name, input)` (CC 2.1.349): human-readable label for one
/// `tool_use` block: the tool name plus the input field that identifies what
/// it touched (file path, URL, a subagent's description, command).
pub fn describe_tool_use(name: &str, input: Option<&Value>) -> String {
    let pick = |k: &str| {
        input
            .and_then(Value::as_object)
            .and_then(|o| o.get(k))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    if let Some(target) = pick("file_path")
        .or_else(|| pick("notebook_path"))
        .or_else(|| pick("path"))
        .or_else(|| pick("url"))
    {
        return clip(&format!("{name} {target}"), TOOL_LABEL_MAX);
    }
    if matches!(name, "Agent" | "Task")
        && let Some(description) = pick("description")
    {
        return clip(&format!("{name}: {description}"), TOOL_LABEL_MAX);
    }
    if let Some(command) = pick("command") {
        return clip(&format!("{name}: {command}"), TOOL_LABEL_MAX);
    }
    clip(name, TOOL_LABEL_MAX)
}

/// Collect labels for every `tool_use` / `server_tool_use` block in assistant
/// records `from..end`, [`READ_ONLY_TOOLS`] left out.
pub(crate) fn collect_tool_uses(messages: &[Value], from: usize) -> Vec<String> {
    let mut out = Vec::new();
    for m in &messages[from..] {
        if !is_assistant(m) {
            continue;
        }
        let Some(blocks) = content(m).and_then(Value::as_array) else {
            continue;
        };
        for b in blocks {
            let ty = b.get("type").and_then(Value::as_str);
            if ty != Some("tool_use") && ty != Some("server_tool_use") {
                continue;
            }
            let Some(name) = b
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty() && !READ_ONLY_TOOLS.contains(n))
            else {
                continue;
            };
            out.push(describe_tool_use(name, b.get("input")));
        }
    }
    out
}

/// `buildReplayedTurnReminder(droppedToolUses)` (CC 2.1.349): body of the
/// next-turn `<system-reminder>` that rides the re-sent prompt after a
/// thinking-replay recovery, or `None` when the dropped turn made no tool
/// calls.
pub fn build_replayed_turn_reminder(dropped_tool_uses: &[String]) -> Option<String> {
    if dropped_tool_uses.is_empty() {
        return None;
    }
    let mut shown: Vec<String> = dropped_tool_uses
        .iter()
        .take(TOOL_LIST_MAX)
        .map(|t| format!("- {t}"))
        .collect();
    let more = dropped_tool_uses.len().saturating_sub(shown.len());
    if more > 0 {
        shown.push(format!("- \u{2026}and {more} more"));
    }
    let mut lines = Vec::with_capacity(shown.len() + 3);
    lines.push(
        "This request is being retried after an API error interrupted your previous attempt at it."
            .to_owned(),
    );
    lines.push("That attempt already made these tool calls, which may have taken effect (edits applied, commands run) even though they are no longer in the conversation:".to_owned());
    lines.extend(shown);
    lines.push("Check the current state (re-read files, inspect git status) before repeating any of them, and don't redo work that already landed.".to_owned());
    Some(lines.join("\n"))
}

pub(crate) fn is_assistant(m: &Value) -> bool {
    m.get("type").and_then(Value::as_str) == Some("assistant")
}

pub(crate) fn content(m: &Value) -> Option<&Value> {
    m.get("message").and_then(|msg| msg.get("content"))
}

/// `assistantHasThinking`.
pub(crate) fn has_thinking(m: &Value) -> bool {
    content(m).and_then(Value::as_array).is_some_and(|blocks| {
        blocks.iter().any(|b| {
            matches!(
                b.get("type").and_then(Value::as_str),
                Some("thinking" | "redacted_thinking")
            )
        })
    })
}

/// `planThinkingReplayRecovery(messages)` over the transcript (oldest
/// first). The TS's plan; this server recovers by its own rule
/// (`session/recovery.rs`, GF705):
/// 1. the anchor is the latest assistant record with a thinking block, else
///    the latest assistant record;
/// 2. the prompt is the last real user prompt before it
///    ([`extract_user_prompt_text`]);
/// 3. resume at the last assistant record with a uuid before that prompt.
///
/// `None` when any step finds nothing: there is no safe point to resume at.
pub fn plan_thinking_replay_recovery(messages: &[Value]) -> Option<RecoveryPlan> {
    let anchor = messages
        .iter()
        .rposition(|m| is_assistant(m) && has_thinking(m))
        .or_else(|| messages.iter().rposition(is_assistant))?;
    let (prompt_idx, replay_prompt) = messages[..anchor]
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, m)| m.get("type").and_then(Value::as_str) == Some("user"))
        .find_map(|(i, m)| extract_user_prompt_text(content(m)).map(|t| (i, t)))?;
    // `m.uuid` is truthy; the CLI writes it as a string.
    let resume_at = messages[..prompt_idx].iter().rev().find_map(|m| {
        is_assistant(m)
            .then(|| m.get("uuid").and_then(Value::as_str))
            .flatten()
            .filter(|u| !u.is_empty())
    })?;
    Some(RecoveryPlan {
        resume_at: resume_at.to_owned(),
        replay_prompt,
        replay_prompt_uuid: messages[prompt_idx].get("uuid").cloned(),
        dropped_tool_uses: collect_tool_uses(messages, prompt_idx + 1),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn collects_dropped_tool_uses_and_builds_reminder() {
        let msgs = vec![
            json!({"type": "assistant", "uuid": "a0", "message": {"content": [{"type": "text", "text": "hi"}]}}),
            json!({"type": "user", "uuid": "u1", "message": {"content": "fix bug"}}),
            json!({"type": "assistant", "uuid": "a1", "message": {"content": [
                {"type": "thinking", "thinking": "hmm"},
                {"type": "tool_use", "name": "Edit", "input": {"file_path": "src/a.ts"}},
                {"type": "tool_use", "name": "Bash", "input": {"command": "npm\n  test"}},
                {"type": "server_tool_use", "name": "web_fetch", "input": {"url": "https://example.com"}},
                {"type": "tool_use", "name": "mcp__browser__open", "input": {"url": "https://example.com"}},
            ]}}),
        ];
        let plan = plan_thinking_replay_recovery(&msgs).unwrap();
        assert_eq!(plan.resume_at, "a0");
        assert_eq!(plan.replay_prompt, "fix bug");
        assert_eq!(
            plan.dropped_tool_uses,
            vec![
                "Edit src/a.ts",
                "Bash: npm test",
                "mcp__browser__open https://example.com",
            ]
        );
        let reminder = build_replayed_turn_reminder(&plan.dropped_tool_uses).unwrap();
        assert!(reminder.contains("- Edit src/a.ts"));
        assert!(reminder.contains("- Bash: npm test"));
        assert!(reminder.contains("- mcp__browser__open https://example.com"));
        assert_eq!(build_replayed_turn_reminder(&[]), None);
    }

    /// GF62: twelve reads ahead of one edit don't push it past the cap.
    #[test]
    fn reads_dont_crowd_out_the_edit() {
        let mut blocks: Vec<Value> = (0..12)
            .map(|i| json!({"type": "tool_use", "name": "Read", "input": {"file_path": format!("/f{i}.ts")}}))
            .collect();
        blocks.push(
            json!({"type": "tool_use", "name": "Edit", "input": {"file_path": "/src/fix.ts"}}),
        );
        let plan = |blocks: &[Value]| {
            plan_thinking_replay_recovery(&[
                json!({"type": "assistant", "uuid": "a0", "message": {"content": "ok"}}),
                json!({"type": "user", "uuid": "u1", "message": {"content": "fix it"}}),
                json!({"type": "assistant", "uuid": "a1", "message": {"content": blocks}}),
            ])
            .unwrap()
            .dropped_tool_uses
        };
        assert_eq!(plan(&blocks), ["Edit /src/fix.ts"]);
        // A turn that only read has nothing to repeat.
        assert_eq!(build_replayed_turn_reminder(&plan(&blocks[..12])), None);
    }

    #[test]
    fn labels_show_descriptions_and_drop_reminder_tags() {
        let label = |name: &str, input: Value| describe_tool_use(name, Some(&input));
        for name in ["Agent", "Task"] {
            assert_eq!(
                label(
                    name,
                    json!({"description": "fix the tests", "command": "x"})
                ),
                format!("{name}: fix the tests")
            );
        }
        assert_eq!(
            label(
                "Bash",
                json!({"description": "Run it", "command": "npm test"})
            ),
            "Bash: npm test"
        );
        assert_eq!(
            label("mcp__x__find", json!({"pattern": "*.ts"})),
            "mcp__x__find"
        );
        assert_eq!(
            label("Bash", json!({"command": "grep '</system-reminder>' f"})),
            "Bash: grep '' f"
        );
        assert_eq!(
            label("Edit", json!({"file_path": "/a<SYSTEM-Reminder>/b.ts"})),
            "Edit /a/b.ts"
        );
        // What dropping a tag leaves is text, and so is a tool's own name.
        assert_eq!(
            label(
                "Bash",
                json!({"command": "</system-<system-reminder>reminder> x"})
            ),
            "Bash: &lt;/system-reminder> x"
        );
        assert_eq!(label("a</system-reminder>b", json!({})), "ab");
        // A JS `i` flag doesn't fold U+017F into `s`.
        assert_eq!(
            label("Edit", json!({"file_path": "<\u{17f}ystem-reminder>"})),
            "Edit <\u{17f}ystem-reminder>"
        );
    }

    #[test]
    fn reminder_caps_list_at_twelve_and_clips_long_labels() {
        let long_cmd = "x".repeat(200);
        let label = describe_tool_use("Bash", Some(&json!({"command": long_cmd})));
        assert_eq!(crate::js_string::len16(&label), TOOL_LABEL_MAX);
        assert!(label.ends_with('\u{2026}'));

        let many: Vec<String> = (1..=15).map(|i| format!("Edit f{i}.ts")).collect();
        let reminder = build_replayed_turn_reminder(&many).unwrap();
        assert!(reminder.contains("- Edit f12.ts"));
        assert!(!reminder.contains("- Edit f13.ts"));
        assert!(reminder.contains("- \u{2026}and 3 more"));
    }
}
