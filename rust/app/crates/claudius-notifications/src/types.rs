//! `lib/shared/notifications.ts`: the row the routes answer and the kinds.

use serde::Deserialize;
use serde_json::Value;

/// `NotificationKind`'s values.
pub const PERMISSION_REQUEST: &str = "permission_request";
pub const ASK_USER_QUESTION: &str = "ask_user_question";
pub const PLAN_APPROVAL_REQUEST: &str = "plan_approval_request";
pub const SESSION_ERROR: &str = "session_error";
pub const SESSION_IDLE: &str = "session_idle";
pub const SCHEDULED_RUN_FINISHED: &str = "scheduled_run_finished";

/// `ACTIONABLE_KINDS`: the agent is blocked on the user until they answer.
pub const ACTIONABLE_KINDS: [&str; 3] =
    [PERMISSION_REQUEST, ASK_USER_QUESTION, PLAN_APPROVAL_REQUEST];

/// `isActionableKind(kind)`.
pub fn is_actionable_kind(kind: &str) -> bool {
    ACTIONABLE_KINDS.contains(&kind)
}

/// `NotificationRow`: the wire shape of `/api/notifications` and the
/// stream's `notification` event.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationRow {
    pub id: String,
    pub workspace_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub job_id: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub payload: Option<Value>,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub read_at: Option<f64>,
}

impl NotificationRow {
    /// A row from its JSON; `None` for one that doesn't have the shape
    /// (the server never sends one).
    pub fn from_json(v: &Value) -> Option<NotificationRow> {
        serde_json::from_value(v.clone()).ok()
    }

    /// `row.readAt == null`.
    pub fn unread(&self) -> bool {
        self.read_at.is_none()
    }

    /// `row.body` as JS reads it for truthiness (`!!row.body`).
    pub fn body_text(&self) -> Option<&str> {
        self.body.as_deref().filter(|b| !b.is_empty())
    }
}

/// `data.items ?? []`: the rows of a list answer.
pub fn rows_of(body: &Value) -> Vec<NotificationRow> {
    body.get("items")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(NotificationRow::from_json).collect())
        .unwrap_or_default()
}

/// `KindIcon`: the lucide icon of a kind (`Bell` for any other).
pub fn kind_icon(kind: &str) -> &'static str {
    match kind {
        PERMISSION_REQUEST => "KeySquare",
        ASK_USER_QUESTION => "HelpCircle",
        PLAN_APPROVAL_REQUEST => "Sparkles",
        SESSION_ERROR => "AlertCircle",
        SESSION_IDLE => "Hourglass",
        SCHEDULED_RUN_FINISHED => "Calendar",
        _ => "Bell",
    }
}
