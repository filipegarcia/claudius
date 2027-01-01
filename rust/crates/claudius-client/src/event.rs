//! `ServerEvent` (lib/shared/events.ts): one message of a session's SSE
//! stream, as `onmessage` parses it, keyed by its `type`.
//!
//! The hook reads these without validating them, so the payloads here don't
//! either: each field the hook reads is a [`Field`], the JSON value as sent
//! or `None` when the key is missing (`undefined`), and the handler applies
//! the TS's own coercions (`?? null`, truthiness, `=== "running"`). A
//! payload with a missing or odd field still parses into its variant, the
//! way the TS still runs the handler. Events whose handler stores the whole
//! object (`setFeedbackSurvey(ev)`) keep it as a [`JsObject`].
//!
//! Every type the server sends has a variant. The ones a later U01 slice
//! ports still carry their raw object ([`JsObject`]) until that slice types
//! them; [`ServerEvent::Unknown`] is any other `type`, or a message that
//! isn't an object, kept as it came.

use std::fmt;

use serde::de::{self, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

use crate::JsThrow;
use crate::fast_parse::StrKey;

/// A JSON object as sent, in its key order.
pub type JsObject = Map<String, Value>;

/// A field the hook reads off an event: `None` for a missing key (JS
/// `undefined`), else the value as sent, `null` included.
pub type Field = Option<Value>;

/// Deserializes a present key as `Some`, `null` included (serde's `Option`
/// would read `null` as `None`); with `#[serde(default)]` a missing key is
/// `None`.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Field, D::Error> {
    Value::deserialize(d).map(Some)
}

macro_rules! payload {
    ($(#[$doc:meta])* $name:ident { $($(#[$fdoc:meta])* $field:ident: $key:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Default, PartialEq, Deserialize)]
        pub struct $name {
            $(
                $(#[$fdoc])*
                #[serde(default, rename = $key, deserialize_with = "present")]
                pub $field: Field,
            )*
        }

        impl $name {
            fn from_map(mut obj: JsObject) -> Self {
                Self {
                    $( $field: obj.remove($key), )*
                }
            }

            fn from_map_access<'de, A: MapAccess<'de>>(map: &mut A) -> Result<Self, A::Error> {
                let mut out = Self::default();
                while let Some(k) = map.next_key::<StrKey<'de>>()? {
                    match k.as_str() {
                        "type" => return Err(de::Error::custom("duplicate `type`")),
                        $( $key => out.$field = Some(map.next_value::<Value>()?), )*
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
    };
}

payload!(
    /// `SessionReadyEvent`.
    ReadyEvent {
        session_id: "sessionId",
        agent: "agent",
        fallback_model: "fallbackModel",
        /// Missing means "keep the path you have"; `null` clears it.
        transcript_path: "transcriptPath",
        account: "account",
    }
);

payload!(
    /// `HolderChangedEvent`: which tab holds the write lock.
    HolderChangedEvent {
        holder_id: "holderId"
    }
);

payload!(
    /// `ClaimLostEvent` (U23a): another Claudius process took the session
    /// over (`owner`: `{ pid, host, takenAt }`), and this server closed its
    /// CLI.
    ClaimLostEvent { owner: "owner" }
);

payload!(
    /// Rust only (GF1034): where else the chat is open now, or `null`.
    OpenElsewhereEvent { info: "info" }
);

payload!(
    /// `SessionErrorEvent`.
    ErrorEvent {
        message: "message",
        session_ended: "sessionEnded",
    }
);

payload!(
    /// `CwdChangedEvent`: the agent's effective working directory, and
    /// what moved it (`source`; `"cd"` is Claude's own `cd`, CC 2.1.337).
    CwdChangedEvent {
        cwd: "cwd",
        source: "source",
    }
);

payload!(
    /// `SessionTitleEvent`.
    SessionTitleEvent { title: "title" }
);

payload!(
    /// `GoalChangedEvent`: the whole goal state (`goal` falsy clears it).
    GoalChangedEvent {
        goal: "goal",
        achieved: "achieved",
        summary: "summary",
        set_at: "setAt",
        achieved_at: "achievedAt",
        ended_by: "endedBy",
    }
);

payload!(
    /// `SessionAccountChangedEvent`.
    AccountChangedEvent { account: "account" }
);

payload!(
    /// `AgentChangedEvent`.
    AgentChangedEvent { agent: "agent" }
);

payload!(
    /// `ModeChangedEvent`.
    ModeChangedEvent { mode: "mode" }
);

payload!(
    /// `TipsEvent`: the spinner-tip catalog, and the `spinnerVerbs`
    /// setting (CC 2.1.332).
    TipsEvent {
        tips: "tips",
        spinner_verbs: "spinnerVerbs",
    }
);

payload!(
    /// `McpNeedsAuthNoticeEvent` / `McpDisconnectedNoticeEvent`.
    McpNoticeEvent { servers: "servers" }
);

payload!(
    /// `SessionRecapEvent`.
    SessionRecapEvent {
        text: "text",
        at: "at",
        origin: "origin",
    }
);

payload!(
    /// `SessionRecapErrorEvent`.
    SessionRecapErrorEvent {
        reason: "reason",
        message: "message",
    }
);

payload!(
    /// `TurnStatusEvent`: the server's "is the agent busy?".
    TurnStatusEvent {
        status: "status",
        background_tasks: "backgroundTasks",
    }
);

payload!(
    /// `ReplayDoneEvent`: the end of the subscribe replay.
    ReplayDoneEvent {
        has_more_above: "hasMoreAbove"
    }
);

payload!(
    /// `PromptSettledEvent`: a pending prompt left the server's set
    /// (answered, aborted with its tool call, or drained).
    PromptSettledEvent {
        kind: "kind",
        request_id: "requestId",
    }
);

payload!(
    /// `PlanApprovalRequestEvent`: an ExitPlanMode plan to approve.
    PlanApprovalRequestEvent {
        request_id: "requestId",
        tool_use_id: "toolUseId",
        plan: "plan",
        raw: "raw",
        // Of a subagent's plan (GF790).
        agent_id: "agentId",
    }
);

payload!(
    /// `LoopWakeupsCancelledEvent` (CC 2.1.346): a user Stop ended pending
    /// self-paced `/loop` wake-ups inside the engine.
    LoopWakeupsCancelledEvent {
        at: "at",
        count: "count",
    }
);

#[derive(Debug, Clone, PartialEq)]
pub enum ServerEvent {
    Ready(ReadyEvent),
    HolderChanged(HolderChangedEvent),
    ClaimLost(ClaimLostEvent),
    OpenElsewhere(OpenElsewhereEvent),
    Error(ErrorEvent),
    CwdChanged(CwdChangedEvent),
    SessionTitle(SessionTitleEvent),
    GoalChanged(GoalChangedEvent),
    AccountChanged(AccountChangedEvent),
    AgentChanged(AgentChangedEvent),
    ModeChanged(ModeChangedEvent),
    Tips(TipsEvent),
    /// Stored whole as the survey prompt.
    FeedbackSurvey(JsObject),
    /// The four one-shot banners, each stored whole.
    OpusOverloadNudge(JsObject),
    LongContextCreditsRequired(JsObject),
    AuthFailedRequired(JsObject),
    TokenExpiringRequired(JsObject),
    McpNeedsAuthNotice(McpNoticeEvent),
    McpDisconnectedNotice(McpNoticeEvent),
    SessionRecap(SessionRecapEvent),
    SessionRecapError(SessionRecapErrorEvent),
    TurnStatus(TurnStatusEvent),
    ReplayDone(ReplayDoneEvent),
    // Ported by later U01 slices; the reducer ignores them until then.
    /// `{ type: "sdk", message, at }`: the message is read unchecked, as
    /// the TS does (`sdk.rs`; U01d, with U01e / U01g / U01h still to come).
    Sdk(JsObject),
    /// U01f: the three queued prompts, each stored whole.
    PermissionRequest(JsObject),
    AskUserQuestion(JsObject),
    McpElicitationRequest(JsObject),
    PromptSettled(PromptSettledEvent),
    PlanApprovalRequest(PlanApprovalRequestEvent),
    LoopWakeupsCancelled(LoopWakeupsCancelledEvent),
    /// U01i.
    EffortApplied(JsObject),
    ModelChanged(JsObject),
    AdvisorDisabledOnModelChange(JsObject),
    UsageSnapshot(JsObject),
    PlanUsage(JsObject),
    PlanUsageUnavailable(JsObject),
    /// U01g (`task_events.rs`).
    TaskSnapshot(JsObject),
    TodosAutoCleared(JsObject),
    /// U01h.
    SessionSnapshot(JsObject),
    /// U01j.
    QueueUpdated(JsObject),
    /// The hook has no handler for it.
    AccountAutoRotated(JsObject),
    /// Any other `type`, or a message that isn't an object (`null`, `5`,
    /// `[...]`), as it came.
    Unknown(Value),
}

/// Single-pass `ServerEvent` deserializer: reads typed variants directly from
/// `MapAccess` when `"type"` is the first key (no intermediate `JsObject` or
/// `from_value` pass), and bails on duplicate `"type"` so `ServerEvent::parse`
/// can fall back to `js_string::parse` -> `from_value`.
struct SinglePassServerEvent(ServerEvent);

impl<'de> Deserialize<'de> for SinglePassServerEvent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = SinglePassServerEvent;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::Null)))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::Bool(v))))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::from(v))))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::from(v))))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::from(v))))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::String(
                    v.to_owned(),
                ))))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::String(
                    v,
                ))))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(v) = seq.next_element::<Value>()? {
                    items.push(v);
                }
                Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::Array(
                    items,
                ))))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let Some(first_key) = map.next_key::<StrKey<'de>>()? else {
                    return Ok(SinglePassServerEvent(ServerEvent::Unknown(Value::Object(
                        Map::new(),
                    ))));
                };
                if first_key.as_str() == "type" {
                    let first_val = map.next_value::<Value>()?;
                    if let Value::String(ref kind) = first_val {
                        let typed = match kind.as_str() {
                            "ready" => {
                                Some(ServerEvent::Ready(ReadyEvent::from_map_access(&mut map)?))
                            }
                            "holder_changed" => Some(ServerEvent::HolderChanged(
                                HolderChangedEvent::from_map_access(&mut map)?,
                            )),
                            "claim_lost" => Some(ServerEvent::ClaimLost(
                                ClaimLostEvent::from_map_access(&mut map)?,
                            )),
                            "open_elsewhere" => Some(ServerEvent::OpenElsewhere(
                                OpenElsewhereEvent::from_map_access(&mut map)?,
                            )),
                            "error" => {
                                Some(ServerEvent::Error(ErrorEvent::from_map_access(&mut map)?))
                            }
                            "cwd_changed" => Some(ServerEvent::CwdChanged(
                                CwdChangedEvent::from_map_access(&mut map)?,
                            )),
                            "session_title" => Some(ServerEvent::SessionTitle(
                                SessionTitleEvent::from_map_access(&mut map)?,
                            )),
                            "goal_changed" => Some(ServerEvent::GoalChanged(
                                GoalChangedEvent::from_map_access(&mut map)?,
                            )),
                            "account_changed" => Some(ServerEvent::AccountChanged(
                                AccountChangedEvent::from_map_access(&mut map)?,
                            )),
                            "agent_changed" => Some(ServerEvent::AgentChanged(
                                AgentChangedEvent::from_map_access(&mut map)?,
                            )),
                            "mode_changed" => Some(ServerEvent::ModeChanged(
                                ModeChangedEvent::from_map_access(&mut map)?,
                            )),
                            "tips" => {
                                Some(ServerEvent::Tips(TipsEvent::from_map_access(&mut map)?))
                            }
                            "mcp_needs_auth_notice" => Some(ServerEvent::McpNeedsAuthNotice(
                                McpNoticeEvent::from_map_access(&mut map)?,
                            )),
                            "mcp_disconnected_notice" => Some(ServerEvent::McpDisconnectedNotice(
                                McpNoticeEvent::from_map_access(&mut map)?,
                            )),
                            "session_recap" => Some(ServerEvent::SessionRecap(
                                SessionRecapEvent::from_map_access(&mut map)?,
                            )),
                            "session_recap_error" => Some(ServerEvent::SessionRecapError(
                                SessionRecapErrorEvent::from_map_access(&mut map)?,
                            )),
                            "turn_status" => Some(ServerEvent::TurnStatus(
                                TurnStatusEvent::from_map_access(&mut map)?,
                            )),
                            "replay_done" => Some(ServerEvent::ReplayDone(
                                ReplayDoneEvent::from_map_access(&mut map)?,
                            )),
                            "prompt_settled" => Some(ServerEvent::PromptSettled(
                                PromptSettledEvent::from_map_access(&mut map)?,
                            )),
                            "plan_approval_request" => Some(ServerEvent::PlanApprovalRequest(
                                PlanApprovalRequestEvent::from_map_access(&mut map)?,
                            )),
                            "loop_wakeups_cancelled" => Some(ServerEvent::LoopWakeupsCancelled(
                                LoopWakeupsCancelledEvent::from_map_access(&mut map)?,
                            )),
                            _ => None,
                        };
                        if let Some(ev) = typed {
                            return Ok(SinglePassServerEvent(ev));
                        }
                    }
                    let mut obj = Map::new();
                    obj.insert("type".to_owned(), first_val);
                    while let Some((k, v)) = map.next_entry::<String, Value>()? {
                        obj.insert(k, v);
                    }
                    return Ok(SinglePassServerEvent(ServerEvent::from_value(
                        Value::Object(obj),
                    )));
                }
                let mut obj = Map::new();
                obj.insert(first_key.0.into_owned(), map.next_value::<Value>()?);
                while let Some((k, v)) = map.next_entry::<String, Value>()? {
                    obj.insert(k, v);
                }
                Ok(SinglePassServerEvent(ServerEvent::from_value(
                    Value::Object(obj),
                )))
            }
        }
        d.deserialize_any(V)
    }
}

impl ServerEvent {
    /// `JSON.parse(data)` of an SSE message, or V8's `SyntaxError`.
    pub fn parse(data: &str) -> Result<Self, JsThrow> {
        if let Ok(SinglePassServerEvent(ev)) = serde_json::from_str(data) {
            return Ok(ev);
        }
        claudius_core::js_string::read(data)
            .map(|read| Self::from_value(read.value))
            .map_err(|message| JsThrow {
                name: "SyntaxError",
                message,
            })
    }

    /// The event a parsed message is.
    pub fn from_value(v: Value) -> Self {
        let Value::Object(obj) = v else {
            return Self::Unknown(v);
        };
        let Some(kind) = obj.get("type").and_then(Value::as_str) else {
            return Self::Unknown(Value::Object(obj));
        };
        match kind {
            "ready" => Self::Ready(ReadyEvent::from_map(obj)),
            "holder_changed" => Self::HolderChanged(HolderChangedEvent::from_map(obj)),
            "claim_lost" => Self::ClaimLost(ClaimLostEvent::from_map(obj)),
            "open_elsewhere" => Self::OpenElsewhere(OpenElsewhereEvent::from_map(obj)),
            "error" => Self::Error(ErrorEvent::from_map(obj)),
            "cwd_changed" => Self::CwdChanged(CwdChangedEvent::from_map(obj)),
            "session_title" => Self::SessionTitle(SessionTitleEvent::from_map(obj)),
            "goal_changed" => Self::GoalChanged(GoalChangedEvent::from_map(obj)),
            "account_changed" => Self::AccountChanged(AccountChangedEvent::from_map(obj)),
            "agent_changed" => Self::AgentChanged(AgentChangedEvent::from_map(obj)),
            "mode_changed" => Self::ModeChanged(ModeChangedEvent::from_map(obj)),
            "tips" => Self::Tips(TipsEvent::from_map(obj)),
            "feedback_survey" => Self::FeedbackSurvey(obj),
            "opus_overload_nudge" => Self::OpusOverloadNudge(obj),
            "long_context_credits_required" => Self::LongContextCreditsRequired(obj),
            "auth_failed_required" => Self::AuthFailedRequired(obj),
            "token_expiring_required" => Self::TokenExpiringRequired(obj),
            "mcp_needs_auth_notice" => Self::McpNeedsAuthNotice(McpNoticeEvent::from_map(obj)),
            "mcp_disconnected_notice" => Self::McpDisconnectedNotice(McpNoticeEvent::from_map(obj)),
            "session_recap" => Self::SessionRecap(SessionRecapEvent::from_map(obj)),
            "session_recap_error" => Self::SessionRecapError(SessionRecapErrorEvent::from_map(obj)),
            "turn_status" => Self::TurnStatus(TurnStatusEvent::from_map(obj)),
            "replay_done" => Self::ReplayDone(ReplayDoneEvent::from_map(obj)),
            "sdk" => Self::Sdk(obj),
            "permission_request" => Self::PermissionRequest(obj),
            "ask_user_question" => Self::AskUserQuestion(obj),
            "mcp_elicitation_request" => Self::McpElicitationRequest(obj),
            "prompt_settled" => Self::PromptSettled(PromptSettledEvent::from_map(obj)),
            "plan_approval_request" => {
                Self::PlanApprovalRequest(PlanApprovalRequestEvent::from_map(obj))
            }
            "loop_wakeups_cancelled" => {
                Self::LoopWakeupsCancelled(LoopWakeupsCancelledEvent::from_map(obj))
            }
            "effort_applied" => Self::EffortApplied(obj),
            "model_changed" => Self::ModelChanged(obj),
            "advisor_disabled_on_model_change" => Self::AdvisorDisabledOnModelChange(obj),
            "usage_snapshot" => Self::UsageSnapshot(obj),
            "plan_usage" => Self::PlanUsage(obj),
            "plan_usage_unavailable" => Self::PlanUsageUnavailable(obj),
            "task_snapshot" => Self::TaskSnapshot(obj),
            "todos_auto_cleared" => Self::TodosAutoCleared(obj),
            "session_snapshot" => Self::SessionSnapshot(obj),
            "queue:updated" => Self::QueueUpdated(obj),
            "account_auto_rotated" => Self::AccountAutoRotated(obj),
            _ => Self::Unknown(Value::Object(obj)),
        }
    }
}

impl<'de> Deserialize<'de> for ServerEvent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d).map(Self::from_value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fields_tell_missing_from_null() {
        let ServerEvent::Ready(r) = ServerEvent::from_value(json!({
            "type": "ready", "sessionId": "s", "transcriptPath": null, "agent": 5
        })) else {
            panic!("not ready");
        };
        assert_eq!(r.session_id, Some(json!("s")));
        assert_eq!(r.transcript_path, Some(Value::Null));
        assert_eq!(r.agent, Some(json!(5)));
        assert_eq!(r.account, None);
    }

    #[test]
    fn unknown_and_unported_types_keep_their_payload() {
        let raw = json!({ "type": "brand_new", "x": 1 });
        assert_eq!(
            ServerEvent::from_value(raw.clone()),
            ServerEvent::Unknown(raw)
        );
        assert_eq!(
            ServerEvent::from_value(json!({ "type": 5 })),
            ServerEvent::Unknown(json!({ "type": 5 }))
        );
        assert_eq!(
            ServerEvent::from_value(json!(null)),
            ServerEvent::Unknown(Value::Null)
        );
        let ServerEvent::QueueUpdated(q) =
            ServerEvent::from_value(json!({ "type": "queue:updated", "queue": [] }))
        else {
            panic!("not queue:updated");
        };
        assert_eq!(q.get("queue"), Some(&json!([])));
        let e: ServerEvent = serde_json::from_str(r#"{"type":"tips"}"#).unwrap();
        assert_eq!(
            e,
            ServerEvent::Tips(TipsEvent {
                tips: None,
                spinner_verbs: None
            })
        );
        assert_eq!(ServerEvent::parse("{").unwrap_err().name, "SyntaxError");
    }

    #[test]
    fn single_pass_parse_matches_value_parse_on_edge_cases() {
        let cases = [
            // Typed variants: missing optional fields, null vs missing, extra unknown fields.
            r#"{"type":"ready"}"#,
            r#"{"type":"ready","sessionId":"s","transcriptPath":null,"extra":{"nested":[1,2]}}"#,
            r#"{"sessionId":"s","type":"ready"}"#,
            r#"{"type":"turn_status","status":"running","status":"idle","ignored":true}"#,
            // Duplicate `type` key must preserve earlier unknown fields if final type is Unknown.
            r#"{"type":"ready","extra":1,"type":"brand_new"}"#,
            r#"{"type":"ready","sessionId":"a","type":"tips","tips":["x"]}"#,
            // Non-object & unknown types.
            r#"null"#,
            r#"true"#,
            r#"123"#,
            r#""hello""#,
            r#"[1,2]"#,
            r#"{}"#,
            r#"{"type":null}"#,
            r#"{"type":"brand_new","x":1}"#,
            // Lone-surrogate escape & overflow number.
            r#"{"type":"session_title","title":"\ud800"}"#,
            r#"{"type":"turn_status","status":"idle","backgroundTasks":1e400}"#,
            // Malformed JSON -> exact V8 SyntaxError message.
            r#""#,
            r#"{"#,
            r#"{bad}"#,
            r#"{}x"#,
        ];
        for raw in cases {
            let got = ServerEvent::parse(raw);
            let want = claudius_core::js_string::parse(raw)
                .map(ServerEvent::from_value)
                .map_err(|message| JsThrow {
                    name: "SyntaxError",
                    message,
                });
            assert_eq!(got, want, "mismatch on: {raw}");
        }
    }

    /// GF162: a prompt or message the server passes on, nested past
    /// serde_json's 127 levels, isn't lost on the way to the screen.
    #[test]
    fn a_deep_event_is_read() {
        let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        let input = deep(200);
        let raw = format!(r#"{{"type":"permission_request","requestId":"r","input":{input}}}"#);
        let ev = ServerEvent::parse(&raw).unwrap();
        let ServerEvent::PermissionRequest(p) = &ev else {
            panic!("{ev:?}");
        };
        assert_eq!(p.get("input").unwrap().to_string(), input);
        let raw = format!(r#"{{"type":"tips","x":{}}}"#, deep(100_000));
        assert!(matches!(ServerEvent::parse(&raw), Ok(ServerEvent::Tips(_))));
    }
}
