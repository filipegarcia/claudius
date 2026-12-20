//! `lib/shared/schedule-skip.ts`: the reason codes the scheduler records
//! when a fire doesn't start a run, or a run didn't finish, and the readable
//! text the notification inbox carries for them (CC 2.1.302, 2.1.337, 2.1.347).
//!
//! Also carries [`result_run_note`] (CC 2.1.337 `is_error` → failed) and
//! [`track_last_tool_calls`] / [`question_run_note`] (CC 2.1.347 ended on an
//! unanswered `AskUserQuestion` → `needs_input`).

use std::collections::HashSet;

use claudius_agent::js;
use serde_json::Value;

/// A fire was skipped because the job's previous run was still going.
pub const SKIP_PREVIOUS_RUN: &str = "previous_run_in_progress";
/// A fire was skipped because the job's working folder no longer exists.
pub const SKIP_FOLDER_MISSING: &str = "workspace_folder_missing";
/// The agent stream ended without a final result message.
pub const RUN_ENDED_WITHOUT_RESULT: &str = "session_ended_without_result";
/// Claudius stopped (quit, crashed, restarted) while the run was in flight.
pub const RUN_INTERRUPTED: &str = "interrupted";
/// CC 2.1.337 — auto mode couldn't check an action, so it was refused.
pub const RUN_AUTO_MODE_UNCHECKED: &str = "auto_mode_unchecked";
/// The final result said `is_error: true` but carried no text of its own.
pub const RUN_ENDED_ON_ERROR: &str = "result_is_error";
/// CC 2.1.347 — the run stopped on an `AskUserQuestion` nobody could answer.
pub const RUN_ENDED_WITH_QUESTION: &str = "ended_with_question";

const ASK_USER_QUESTION: &str = "AskUserQuestion";
/// Longest error/question text from a result kept as a run note (UTF-16 units).
const RESULT_NOTE_MAX: usize = 300;

/// `NOTE_TEXT`, in its source order.
const NOTE_TEXT: [(&str, &str); 7] = [
    (SKIP_PREVIOUS_RUN, "The previous run was still in progress"),
    (SKIP_FOLDER_MISSING, "The job's folder no longer exists"),
    (
        RUN_ENDED_WITHOUT_RESULT,
        "The session ended before the run finished",
    ),
    (
        RUN_INTERRUPTED,
        "Claudius stopped while this run was in progress",
    ),
    (
        RUN_AUTO_MODE_UNCHECKED,
        "Auto mode couldn't check an action, so it was refused",
    ),
    (RUN_ENDED_ON_ERROR, "The run ended on an error"),
    (
        RUN_ENDED_WITH_QUESTION,
        "Claude stopped on a question nobody was there to answer",
    ),
];

/// Cut a note down to [`RESULT_NOTE_MAX`] UTF-16 code units, ending in `"…"`
/// when cut (matching JS `text.length > 300 ? text.slice(0, 299) + "…" : text`).
fn clip_note(text: &str) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= RESULT_NOTE_MAX {
        return text.to_owned();
    }
    let mut clipped: String = char::decode_utf16(units[..RESULT_NOTE_MAX - 1].iter().copied())
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    clipped.push('…');
    clipped
}

/// `resultRunNote(r)` (CC 2.1.337): why a run's final `result` message means
/// it failed, or `None` when it succeeded.
pub fn result_run_note(r: &Value) -> Option<String> {
    if let Some(subtype) = r.get("subtype").and_then(Value::as_str)
        && !subtype.is_empty()
        && subtype != "success"
    {
        return Some(subtype.to_owned());
    }
    if r.get("is_error") != Some(&Value::Bool(true)) {
        return None;
    }
    if r.get("permission_denials")
        .and_then(Value::as_array)
        .is_some_and(|denials| {
            denials
                .iter()
                .any(|d| d.get("auto_mode_unchecked").is_some_and(js::truthy))
        })
    {
        return Some(RUN_AUTO_MODE_UNCHECKED.to_owned());
    }
    let text = r
        .get("result")
        .and_then(Value::as_str)
        .map(js::trim)
        .unwrap_or("");
    if text.is_empty() {
        return Some(RUN_ENDED_ON_ERROR.to_owned());
    }
    Some(clip_note(text))
}

/// The tool calls in a run's latest main-thread assistant message that made
/// any. `message_id` groups per-block frames sharing `message.id`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastToolCalls {
    pub message_id: Option<String>,
    pub ids: HashSet<String>,
}

/// `trackLastToolCalls(prev, msg)` (CC 2.1.347): fold one assistant SDK
/// message into `prev`. Subagent frames (`parent_tool_use_id` set) and
/// text-only frames leave `prev` unchanged.
pub fn track_last_tool_calls(prev: LastToolCalls, msg: &Value) -> LastToolCalls {
    if msg.get("parent_tool_use_id").is_some_and(|v| !v.is_null()) {
        return prev;
    }
    let Some(content) = msg
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    else {
        return prev;
    };
    let mut ids = Vec::new();
    for b in content {
        let Some(obj) = b.as_object() else {
            continue;
        };
        if obj.get("type").and_then(Value::as_str) == Some("tool_use")
            && let Some(id) = obj.get("id").and_then(Value::as_str)
        {
            ids.push(id.to_owned());
        }
    }
    if ids.is_empty() {
        return prev;
    }
    let message_id = msg
        .get("message")
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if message_id.is_some() && message_id == prev.message_id {
        let mut merged = prev.ids;
        merged.extend(ids);
        return LastToolCalls {
            message_id,
            ids: merged,
        };
    }
    LastToolCalls {
        message_id,
        ids: ids.into_iter().collect(),
    }
}

/// `questions[0].question` from an `AskUserQuestion` input, trimmed.
fn asked_question(input: Option<&Value>) -> Option<String> {
    let questions = input?.as_object()?.get("questions")?.as_array()?;
    let q = questions.first()?.as_object()?.get("question")?.as_str()?;
    let trimmed = js::trim(q);
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// `questionRunNote(r, last)` (CC 2.1.347): returns the past-tense note plus
/// the question when the run ended on a denied `AskUserQuestion` (i.e. one of
/// the latest main-thread tool calls), or `None` otherwise.
pub fn question_run_note(r: &Value, last: &LastToolCalls) -> Option<String> {
    if let Some(subtype) = r.get("subtype").and_then(Value::as_str)
        && !subtype.is_empty()
        && subtype != "success"
    {
        return None;
    }
    let denial = r
        .get("permission_denials")
        .and_then(Value::as_array)?
        .iter()
        .find(|d| {
            d.get("tool_name").and_then(Value::as_str) == Some(ASK_USER_QUESTION)
                && d.get("tool_use_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty() && last.ids.contains(id))
        })?;
    let question = asked_question(denial.get("tool_input")).or_else(|| {
        r.get("result")
            .and_then(Value::as_str)
            .map(js::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    });
    match question {
        None => Some(RUN_ENDED_WITH_QUESTION.to_owned()),
        Some(q) => Some(format!(
            "{}: {}",
            run_note_text(RUN_ENDED_WITH_QUESTION),
            clip_note(&q)
        )),
    }
}

/// `runNoteText(note)`: the readable text of a known note; an unknown one
/// passes through. A `NOTE_TEXT[note]` lookup, so only a string can match
/// (the scheduler also notes a result's `subtype`, which the CLI could send
/// as anything).
pub fn run_note_text(note: &str) -> &str {
    NOTE_TEXT
        .iter()
        .find(|(code, _)| *code == note)
        .map_or(note, |(_, text)| *text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn known_notes_read_as_text_and_others_pass_through() {
        assert_eq!(
            run_note_text("workspace_folder_missing"),
            "The job's folder no longer exists"
        );
        assert_eq!(
            run_note_text("interrupted"),
            "Claudius stopped while this run was in progress"
        );
        assert_eq!(
            run_note_text("session_ended_without_result"),
            "The session ended before the run finished"
        );
        assert_eq!(
            run_note_text("previous_run_in_progress"),
            "The previous run was still in progress"
        );
        assert_eq!(
            run_note_text("auto_mode_unchecked"),
            "Auto mode couldn't check an action, so it was refused"
        );
        assert_eq!(
            run_note_text("result_is_error"),
            "The run ended on an error"
        );
        assert_eq!(
            run_note_text("ended_with_question"),
            "Claude stopped on a question nobody was there to answer"
        );
        for other in ["error_max_turns", "", "7", "toString", "__proto__"] {
            assert_eq!(run_note_text(other), other, "{other}");
        }
    }

    #[test]
    fn result_run_note_handles_is_error_and_auto_mode_unchecked() {
        assert_eq!(result_run_note(&json!({"subtype": "success"})), None);
        assert_eq!(
            result_run_note(&json!({"subtype": "success", "is_error": false})),
            None
        );
        assert_eq!(
            result_run_note(&json!({"subtype": "error_max_turns"})),
            Some("error_max_turns".into())
        );
        assert_eq!(
            result_run_note(&json!({
                "subtype": "success",
                "is_error": true,
                "permission_denials": [{"tool_name": "Bash", "auto_mode_unchecked": true}]
            })),
            Some(RUN_AUTO_MODE_UNCHECKED.into())
        );
        assert_eq!(
            result_run_note(&json!({
                "subtype": "success",
                "is_error": true,
                "result": "  API rate limit exceeded  "
            })),
            Some("API rate limit exceeded".into())
        );
        assert_eq!(
            result_run_note(&json!({"subtype": "success", "is_error": true})),
            Some(RUN_ENDED_ON_ERROR.into())
        );
    }

    #[test]
    fn question_run_note_tracks_last_top_level_tool_calls() {
        let mut last = LastToolCalls::default();
        // Top-level AskUserQuestion in msg1
        last = track_last_tool_calls(
            last,
            &json!({
                "message": {
                    "id": "m1",
                    "content": [{"type": "tool_use", "id": "tu-ask", "name": "AskUserQuestion"}]
                }
            }),
        );
        // Subagent tool call must NOT overwrite top-level last tool calls
        last = track_last_tool_calls(
            last,
            &json!({
                "parent_tool_use_id": "tu-sub",
                "message": {
                    "id": "m-sub",
                    "content": [{"type": "tool_use", "id": "tu-other", "name": "Read"}]
                }
            }),
        );
        // Text-only frame after denial must NOT overwrite last tool calls
        last = track_last_tool_calls(
            last,
            &json!({
                "message": {
                    "id": "m2",
                    "content": [{"type": "text", "text": "Which branch?"}]
                }
            }),
        );
        let result = json!({
            "subtype": "success",
            "is_error": true,
            "permission_denials": [{
                "tool_name": "AskUserQuestion",
                "tool_use_id": "tu-ask",
                "tool_input": {"questions": [{"question": "Which branch should I deploy?"}]}
            }]
        });
        assert_eq!(
            question_run_note(&result, &last),
            Some(
                "Claude stopped on a question nobody was there to answer: Which branch should I deploy?"
                    .into()
            )
        );

        // If another top-level tool ran afterward, the run did NOT end on the question.
        let moved_on = track_last_tool_calls(
            last,
            &json!({
                "message": {
                    "id": "m3",
                    "content": [{"type": "tool_use", "id": "tu-bash", "name": "Bash"}]
                }
            }),
        );
        assert_eq!(question_run_note(&result, &moved_on), None);
    }
}
