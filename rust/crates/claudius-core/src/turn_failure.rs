//! Why a turn ended early, from its `result`. Not in the TS, which says
//! nothing in the chat and notifies "Claude finished a turn" (GF530).

use claudius_agent::js;
use serde_json::Value;

/// How the turn ended, for the title of its notification; None when it ended
/// well, or the user stopped it, or the CLI doesn't say.
pub fn title(result: &Value) -> Option<&'static str> {
    match text_of(result, "subtype") {
        "error_max_turns" => Some("Claude stopped at the turn limit"),
        "error_max_budget_usd" => Some("Claude stopped at the budget cap"),
        _ if failed(result) => Some("Claude's turn failed"),
        _ => None,
    }
}

/// What to say in the chat. None too where something else says it already: the
/// budget and a start that failed have texts of their own, and an API error is
/// Claude's reply.
pub fn chat_text(result: &Value) -> Option<String> {
    let subtype = text_of(result, "subtype");
    let errors = errors(result);
    if subtype == "error_max_turns" {
        // "Reached maximum number of turns (5)"
        let limit = errors.iter().find_map(|e| {
            let (_, n) = e.trim_end().strip_suffix(')')?.rsplit_once('(')?;
            n.parse::<u64>().ok()
        });
        let limit = match limit {
            Some(1) => "1 turn".to_owned(),
            Some(n) => format!("{n} turns"),
            None => "turns for one message".to_owned(),
        };
        return Some(format!(
            "Stopped: reached the limit of {limit}. Change \"Max turns\" in the workspace settings, then close and reopen this chat."
        ));
    }
    let own = subtype == "error_max_budget_usd"
        || !subtype.starts_with("error_")
        || !text_of(result, "startup_failure_reason").is_empty();
    if own || !failed(result) || errors.is_empty() {
        return None;
    }
    Some(format!("The turn failed: {}", errors.join("; ")))
}

/// The `errors` for people to read.
pub fn errors(result: &Value) -> Vec<&str> {
    let all = result.get("errors").and_then(Value::as_array);
    let texts = all.into_iter().flatten().filter_map(Value::as_str);
    texts
        .map(js::trim)
        .filter(|e| !e.is_empty() && !e.starts_with("[ede_diagnostic]"))
        .collect()
}

fn text_of<'a>(result: &'a Value, key: &str) -> &'a str {
    result.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Without a `terminal_reason` a Stop looks the same.
fn failed(result: &Value) -> bool {
    const NO_FAILURE: [&str; 8] = [
        "",
        "aborted_streaming",
        "aborted_tools",
        "background_requested",
        "completed",
        "conversation_ended",
        "hook_stopped",
        "tool_deferred",
    ];
    result.get("is_error") == Some(&Value::Bool(true))
        && !NO_FAILURE.contains(&text_of(result, "terminal_reason"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_stop_is_no_failure() {
        let result = |subtype: &str, reason: &str, errors: Value| {
            json!({"type": "result", "subtype": subtype, "is_error": true,
                "terminal_reason": reason, "errors": errors})
        };
        let during = "error_during_execution";
        for (reason, errors) in [
            ("aborted_streaming", json!(["Request was aborted."])),
            ("aborted_tools", json!(["x"])),
            ("", json!(["x"])),
        ] {
            let r = result(during, reason, errors);
            assert_eq!((title(&r), chat_text(&r)), (None, None), "{r}");
        }
        let r = result(
            during,
            "model_error",
            json!(["[ede_diagnostic] a", "No model"]),
        );
        assert_eq!(title(&r), Some("Claude's turn failed"));
        assert_eq!(chat_text(&r).unwrap(), "The turn failed: No model");
        let r = result("success", "api_error", json!(["x"]));
        assert_eq!(title(&r), Some("Claude's turn failed"));
        assert_eq!(chat_text(&r), None);
        let r = json!({"subtype": "success", "is_error": false, "terminal_reason": "completed"});
        assert_eq!((title(&r), chat_text(&r)), (None, None));
    }
}
