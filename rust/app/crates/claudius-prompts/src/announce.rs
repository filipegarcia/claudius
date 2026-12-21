//! Waiting-prompt screen-reader announcements (`lib/shared/waiting-prompt-announcement.ts`,
//! CC 2.1.337 & CC 2.1.347).
//!
//! Claudius's permission, question and MCP-input cards don't take focus, so a
//! screen-reader user switching back to a session blocked on a prompt — or
//! already on it when one arrives — hears one polite live-region line for the
//! highest-priority waiting prompt.

use claudius_agent::js;
use serde_json::Value;

use crate::target::PromptState;

/// One announcement line for a waiting prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingPromptAnnouncement {
    /// Stable per prompt, so the same prompt isn't read out twice per visit.
    pub key: String,
    pub message: String,
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn tool_label(p: &Value) -> String {
    let raw = str_field(p, "displayName")
        .filter(|s| !s.is_empty())
        .or_else(|| str_field(p, "toolName").filter(|s| !s.is_empty()))
        .unwrap_or("a tool");
    js::trim(raw).to_owned()
}

/// Pure rule matching `waitingPromptAnnouncement` in
/// `lib/shared/waiting-prompt-announcement.ts`.
///
/// Order matches what covers what on screen:
/// 1. Blocking permission card
/// 2. MCP elicitation modal
/// 3. Plan approval overlay
/// 4. Inline AskUserQuestion card
/// 5. Docked non-blocking auto-mode permission card (ranked last: Claude isn't
///    stalled on it).
pub fn waiting_prompt_announcement(state: &PromptState) -> Option<WaitingPromptAnnouncement> {
    if let Some(p) = &state.permission {
        let non_blocking = p.get("nonBlocking").is_some_and(js::truthy);
        if !non_blocking {
            let id = str_field(p, "requestId").unwrap_or_default();
            let tool = tool_label(p);
            return Some(WaitingPromptAnnouncement {
                key: format!("permission:{id}"),
                message: format!("Claude is waiting for your permission to use {tool}."),
            });
        }
    }
    if let Some(e) = &state.elicitation {
        let id = str_field(e, "requestId").unwrap_or_default();
        let server = str_field(e, "serverName").unwrap_or_default();
        let message = if str_field(e, "mode") == Some("url") {
            format!("{server} is waiting for you to sign in.")
        } else {
            format!("{server} is waiting for your input.")
        };
        return Some(WaitingPromptAnnouncement {
            key: format!("elicitation:{id}"),
            message,
        });
    }
    if let Some(plan) = state.plan.as_object() {
        let id = plan
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Some(WaitingPromptAnnouncement {
            key: format!("plan:{id}"),
            message: "Claude is waiting for you to approve a plan.".to_owned(),
        });
    }
    if let Some(ask) = &state.ask {
        let id = str_field(ask, "requestId").unwrap_or_default();
        let n = ask
            .get("questions")
            .and_then(Value::as_array)
            .map_or(1, Vec::len);
        let message = if n > 1 {
            format!("Claude is waiting for your answers to {n} questions.")
        } else {
            "Claude is waiting for your answer to a question.".to_owned()
        };
        return Some(WaitingPromptAnnouncement {
            key: format!("ask:{id}"),
            message,
        });
    }
    if let Some(p) = &state.non_blocking_permission {
        let id = str_field(p, "requestId").unwrap_or_default();
        let tool = tool_label(p);
        return Some(WaitingPromptAnnouncement {
            key: format!("permission:{id}"),
            message: format!(
                "Auto mode blocked Claude from using {tool}. You can allow it above the message box."
            ),
        });
    }
    None
}

/// Deduplicates waiting-prompt announcements per `(session_id, prompt key)` so
/// each prompt is announced once per visit, and again when returning to the
/// session (`reset`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WaitingPromptTracker {
    session_id: Option<String>,
    last_key: Option<String>,
}

impl WaitingPromptTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the announcement to speak if a new waiting prompt appeared or
    /// the active session changed.
    pub fn check(&mut self, state: &PromptState) -> Option<WaitingPromptAnnouncement> {
        if self.session_id != state.session_id {
            self.session_id = state.session_id.clone();
            self.last_key = None;
        }
        let next = waiting_prompt_announcement(state);
        match next {
            None => {
                self.last_key = None;
                None
            }
            Some(ann) if self.last_key.as_deref() == Some(ann.key.as_str()) => None,
            Some(ann) => {
                self.last_key = Some(ann.key.clone());
                Some(ann)
            }
        }
    }

    /// Clears the dedup key so returning to the session / window announces the
    /// waiting prompt again.
    pub fn reset(&mut self) {
        self.last_key = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn announces_blocking_permission_with_display_name_fallback() {
        let mut s = PromptState {
            permission: Some(
                json!({ "requestId": "p1", "toolName": "Bash", "displayName": "Shell" }),
            ),
            ..Default::default()
        };
        assert_eq!(
            waiting_prompt_announcement(&s),
            Some(WaitingPromptAnnouncement {
                key: "permission:p1".into(),
                message: "Claude is waiting for your permission to use Shell.".into(),
            })
        );
        s.permission = Some(json!({ "requestId": "p2", "toolName": "Edit" }));
        assert_eq!(
            waiting_prompt_announcement(&s).unwrap().message,
            "Claude is waiting for your permission to use Edit."
        );
    }

    #[test]
    fn announces_elicitation_plan_ask_and_non_blocking_in_priority_order() {
        let non_blocking = json!({
            "requestId": "nb1",
            "toolName": "Bash",
            "nonBlocking": true
        });
        let ask = json!({ "requestId": "a1", "questions": [{}, {}] });
        let plan = json!({ "requestId": "pl1", "toolUseId": "t1", "plan": "# P" });
        let elicitation = json!({ "requestId": "e1", "serverName": "github", "mode": "url" });
        let blocking = json!({ "requestId": "p1", "toolName": "Bash" });

        // Non-blocking alone
        let mut s = PromptState {
            non_blocking_permission: Some(non_blocking.clone()),
            ..Default::default()
        };
        assert_eq!(
            waiting_prompt_announcement(&s),
            Some(WaitingPromptAnnouncement {
                key: "permission:nb1".into(),
                message: "Auto mode blocked Claude from using Bash. You can allow it above the message box.".into(),
            })
        );

        // Ask beats non-blocking
        s.ask = Some(ask);
        assert_eq!(
            waiting_prompt_announcement(&s).unwrap().message,
            "Claude is waiting for your answers to 2 questions."
        );

        // Plan beats ask
        s.plan = plan;
        assert_eq!(
            waiting_prompt_announcement(&s).unwrap().message,
            "Claude is waiting for you to approve a plan."
        );

        // Elicitation beats plan
        s.elicitation = Some(elicitation);
        assert_eq!(
            waiting_prompt_announcement(&s).unwrap().message,
            "github is waiting for you to sign in."
        );

        // Blocking permission beats elicitation
        s.permission = Some(blocking);
        assert_eq!(
            waiting_prompt_announcement(&s).unwrap().message,
            "Claude is waiting for your permission to use Bash."
        );
    }

    #[test]
    fn tracker_dedupes_within_visit_and_reannounces_on_session_switch_or_return() {
        let mut tracker = WaitingPromptTracker::new();
        let mut s = PromptState {
            session_id: Some("s1".into()),
            ask: Some(json!({ "requestId": "a1", "questions": [{}] })),
            ..Default::default()
        };
        assert_eq!(
            tracker.check(&s).unwrap().message,
            "Claude is waiting for your answer to a question."
        );
        // Same session + same prompt -> not repeated.
        assert_eq!(tracker.check(&s), None);
        // Return to session / window -> announced again.
        tracker.reset();
        assert!(tracker.check(&s).is_some());
        // Switch to another session with same prompt key -> announced again.
        s.session_id = Some("s2".into());
        assert!(tracker.check(&s).is_some());
    }
}
