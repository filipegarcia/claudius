//! Cross-session peer message source lookup (`lib/shared/peer-source.ts` and
//! `components/chat/PeerMessageHeader.tsx`, U21p5): building the
//! `GET /api/sessions/peer-source` query, parsing its response, choosing the
//! navigation target (chat vs read-only transcript), and formatting the hover
//! tooltip's copy.

use claudius_agent::js;
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use serde_json::Value;

/// Leading body characters sent as the transcript-fallback key
/// (`PEER_SNIPPET_MAX`, `lib/shared/peer-source.ts:26`).
pub const PEER_SNIPPET_MAX: usize = 200;

/// Short-lived cache TTL for resolved peer sources
/// (`SOURCE_TTL_MS`, `PeerMessageHeader.tsx:285`).
pub const SOURCE_TTL_MS: u64 = 60_000;

/// Explainer tooltip heading (`PeerMessageHeader.tsx:167`).
pub const TOOLTIP_HEADING: &str = "Message from another session";

/// Explainer tooltip body (`PeerMessageHeader.tsx:169-173`).
pub const TOOLTIP_EXPLAINER: &str = "Another Claude Code session sent this with its SendMessage tool. You didn't type it. Sessions use these messages to coordinate, for example to avoid editing the same files. This session's agent receives it as a user turn.";

/// `GET /api/sessions/peer-source` payload for a resolved sender
/// (`PeerSourceInfo`, `lib/shared/peer-source.ts:8-21`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerSourceInfo {
    /// The sender's session id (Claude Code session id = Claudius session id).
    pub session_id: String,
    /// The sender's working directory, when known.
    pub cwd: Option<String>,
    /// Registry display name, when the sender is still registered.
    pub name: Option<String>,
    /// True while the sending process is still running.
    pub live: bool,
    /// True when THIS Claudius server is the one running the sender session.
    pub hosted_here: bool,
    /// Claudius workspace whose root is the sender's cwd, if any.
    pub workspace_id: Option<String>,
}

/// Fields of a peer message the resolver keys on
/// (`PeerLookup`, `lib/shared/peer-source.ts:29-40`).
#[derive(Clone, Debug, PartialEq)]
pub struct PeerLookup {
    /// Sender address, e.g. `uds:/tmp/cc-socks/123.sock` (`origin.from`).
    pub from: String,
    /// Kernel-verified pid of the sending CLI process (`origin.verifiedPeerPid`).
    pub pid: Option<f64>,
    /// Per-message id the sender also records in its transcript (`origin.msg_id`).
    pub msg_id: Option<String>,
    /// Decoded message body; only its first `PEER_SNIPPET_MAX` chars are sent.
    pub body: String,
    /// Message timestamp, ms epoch.
    pub at: Option<f64>,
}

/// Where "open sender session" should take the user
/// (`PeerSourceTarget`, `lib/shared/peer-source.ts:64-68`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerSourceTarget {
    /// Open (or resume) the sender in the chat surface of its workspace.
    Chat {
        session_id: String,
        workspace_id: String,
    },
    /// Open the read-only transcript viewer.
    Transcript { href: String },
}

/// Per-query lookup lifecycle (`LookupState`, `PeerMessageHeader.tsx:275-277`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PeerLookupState {
    #[default]
    Idle,
    Loading,
    Found(PeerSourceInfo),
    Missing,
    Error,
}

impl PeerLookupState {
    pub fn source(&self) -> Option<&PeerSourceInfo> {
        match self {
            Self::Found(src) => Some(src),
            _ => None,
        }
    }
}

/// All structured text shown in the peer message hover tooltip
/// (`PeerMessageHeader.tsx:166-193`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerTooltipContent {
    pub heading: &'static str,
    pub explainer: &'static str,
    pub sender: String,
    pub project: Option<String>,
    pub session_short: Option<String>,
    pub status: &'static str,
    pub toggle_hint: &'static str,
}

/// Whether the server has anything to resolve the sender with
/// (`canLookUpPeer`, `lib/shared/peer-source.ts:47-49`).
pub fn can_look_up_peer(p: &PeerLookup) -> bool {
    p.pid.is_some()
        || p.msg_id.as_deref().is_some_and(|s| !s.is_empty())
        || p.from.starts_with("uds:")
        || !p.body.trim().is_empty()
}

/// Percent-encoding matching `encodeURIComponent` (`lib/shared/peer-source.ts`).
pub fn encode_component(s: &str) -> String {
    const KEEP: &[u8] = b"-_.!~*'()";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || KEEP.contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `String(n)` for JS numbers (`pid`, `at`) so whole numbers format without `.0`.
fn format_js_number(n: f64) -> String {
    if n.is_finite() && n.fract() == 0.0 && n >= 0.0 && n <= u64::MAX as f64 {
        (n as u64).to_string()
    } else {
        js::to_string(Some(&serde_json::json!(n)))
    }
}

/// Query string for `GET /api/sessions/peer-source?<qs>`
/// (`peerSourceQuery`, `lib/shared/peer-source.ts:51-62`).
pub fn peer_source_query(p: &PeerLookup) -> String {
    let mut parts = vec![format!("from={}", encode_component(&p.from))];
    if let Some(pid) = p.pid {
        parts.push(format!("pid={}", encode_component(&format_js_number(pid))));
    }
    if let Some(msg_id) = p.msg_id.as_deref().filter(|s| !s.is_empty()) {
        parts.push(format!("msgId={}", encode_component(msg_id)));
    }
    let snippet: String = p.body.trim().chars().take(PEER_SNIPPET_MAX).collect();
    if !snippet.is_empty() {
        parts.push(format!("snippet={}", encode_component(&snippet)));
    }
    if let Some(at) = p.at {
        parts.push(format!("at={}", encode_component(&format_js_number(at))));
    }
    parts.join("&")
}

/// `GET /api/sessions/peer-source?<qs>` fetch request.
pub fn peer_source_request(p: &PeerLookup) -> FetchRequest {
    FetchRequest {
        id: FetchId(0),
        method: "GET",
        url: format!("/api/sessions/peer-source?{}", peer_source_query(p)),
        headers: Vec::new(),
        body: None,
    }
}

/// Parses the response of `GET /api/sessions/peer-source`.
pub fn peer_source_reply(outcome: &FetchOutcome) -> Result<Option<PeerSourceInfo>, String> {
    let status = match outcome {
        FetchOutcome::Response { status, .. } => *status,
        FetchOutcome::Failed(e) => return Err(e.clone()),
    };
    if !(200..300).contains(&status) {
        return Err(format!("peer-source: {status}"));
    }
    let parsed = outcome.read_json()?;
    let Some(source) = parsed.get("source") else {
        return Ok(None);
    };
    if source.is_null() {
        return Ok(None);
    }
    let Some(obj) = source.as_object() else {
        return Err("peer-source: invalid source object".into());
    };
    let Some(session_id) = obj.get("sessionId").and_then(Value::as_str) else {
        return Err("peer-source: missing sessionId".into());
    };
    Ok(Some(PeerSourceInfo {
        session_id: session_id.to_owned(),
        cwd: obj.get("cwd").and_then(Value::as_str).map(str::to_owned),
        name: obj.get("name").and_then(Value::as_str).map(str::to_owned),
        live: obj.get("live").and_then(Value::as_bool).unwrap_or(false),
        hosted_here: obj
            .get("hostedHere")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        workspace_id: obj
            .get("workspaceId")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }))
}

/// Where "open sender session" should take the user
/// (`peerSourceTarget`, `lib/shared/peer-source.ts:81-96`).
pub fn peer_source_target(
    src: &PeerSourceInfo,
    current_workspace_id: Option<&str>,
) -> Option<PeerSourceTarget> {
    let running_elsewhere = src.live && !src.hosted_here;
    if let Some(ws) = src.workspace_id.as_deref().filter(|s| !s.is_empty())
        && !running_elsewhere
    {
        return Some(PeerSourceTarget::Chat {
            session_id: src.session_id.clone(),
            workspace_id: ws.to_owned(),
        });
    }
    let ws = src
        .workspace_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| current_workspace_id.filter(|s| !s.is_empty()))?;
    let dir = src
        .cwd
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|d| format!("?dir={}", encode_component(d)))
        .unwrap_or_default();
    Some(PeerSourceTarget::Transcript {
        href: format!(
            "/{}/sessions/{}{}",
            encode_component(ws),
            encode_component(&src.session_id),
            dir
        ),
    })
}

/// Cross-workspace chat URL (`/${workspaceId}?session=${encodeURIComponent(sessionId)}`).
pub fn chat_href(workspace_id: &str, session_id: &str) -> String {
    format!(
        "/{}?session={}",
        encode_component(workspace_id),
        encode_component(session_id)
    )
}

/// Last path segment (`basename`, `PeerMessageHeader.tsx:271-273`).
pub fn basename(path: &str) -> &str {
    path.split(['/', '\\'])
        .rfind(|s| !s.is_empty())
        .unwrap_or(path)
}

/// `aria-label` of the `↗` open-sender link (`PeerMessageHeader.tsx:150`).
pub fn open_button_label(sender_name: &str) -> String {
    format!("Open {sender_name}'s session")
}

/// Status sentence inside the tooltip (`PeerMessageHeader.tsx:98-106`).
pub fn status_text(
    linkable: bool,
    state: &PeerLookupState,
    target: Option<&PeerSourceTarget>,
) -> &'static str {
    if !linkable {
        "This message doesn't carry enough detail to trace its sender."
    } else {
        match state {
            PeerLookupState::Idle | PeerLookupState::Loading => "Locating the sender session…",
            PeerLookupState::Missing => {
                "Couldn't find the sender session — it may have been deleted."
            }
            PeerLookupState::Error => "Couldn't look up the sender session.",
            PeerLookupState::Found(src) => {
                if src.hosted_here {
                    "Running in this Claudius. The ↗ button opens it."
                } else if src.live {
                    "Running in another process (e.g. a terminal). The ↗ button opens a read-only transcript."
                } else if matches!(target, Some(PeerSourceTarget::Chat { .. })) {
                    "No longer running. The ↗ button reopens it in chat."
                } else {
                    "No longer running. The ↗ button opens its transcript."
                }
            }
        }
    }
}

/// Bottom hint line in the tooltip (`PeerMessageHeader.tsx:191-193`).
pub fn toggle_hint(expanded: bool) -> &'static str {
    if expanded {
        "Click the row to collapse the full message."
    } else {
        "Click the row to expand the full message."
    }
}

/// Builds the tooltip's structured content for a peer header row.
pub fn tooltip_content(
    label: &str,
    expanded: bool,
    linkable: bool,
    state: &PeerLookupState,
    current_workspace_id: Option<&str>,
) -> PeerTooltipContent {
    let src = state.source();
    let target = src.and_then(|s| peer_source_target(s, current_workspace_id));
    let sender = src
        .and_then(|s| s.name.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(label)
        .to_owned();
    let project = src
        .and_then(|s| s.cwd.as_deref())
        .filter(|s| !s.is_empty())
        .map(|cwd| basename(cwd).to_owned());
    let session_short = src.map(|s| s.session_id.chars().take(8).collect());
    PeerTooltipContent {
        heading: TOOLTIP_HEADING,
        explainer: TOOLTIP_EXPLAINER,
        sender,
        project,
        session_short,
        status: status_text(linkable, state, target.as_ref()),
        toggle_hint: toggle_hint(expanded),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(from: &str, body: &str) -> PeerLookup {
        PeerLookup {
            from: from.into(),
            pid: None,
            msg_id: None,
            body: body.into(),
            at: None,
        }
    }

    #[test]
    fn can_look_up_peer_matches_ts_rules() {
        assert!(!can_look_up_peer(&lookup("local_1", "   \n ")));
        assert!(can_look_up_peer(&lookup("uds:/tmp/cc-socks/1.sock", "")));
        assert!(can_look_up_peer(&lookup("local_1", "hello")));
        assert!(can_look_up_peer(&PeerLookup {
            pid: Some(42.0),
            ..lookup("local_1", "")
        }));
        assert!(can_look_up_peer(&PeerLookup {
            msg_id: Some("m-1".into()),
            ..lookup("local_1", "")
        }));
    }

    #[test]
    fn peer_source_query_encodes_fields_and_caps_snippet_by_code_point() {
        let long_body = format!("  {}trailing  ", "é".repeat(PEER_SNIPPET_MAX));
        let p = PeerLookup {
            from: "uds:/tmp/cc-socks/99549.sock".into(),
            pid: Some(48211.0),
            msg_id: Some("5b0f3c1e".into()),
            body: long_body,
            at: Some(1_790_900_041_000.0),
        };
        let qs = peer_source_query(&p);
        assert!(qs.contains("from=uds%3A%2Ftmp%2Fcc-socks%2F99549.sock"));
        assert!(qs.contains("&pid=48211"));
        assert!(qs.contains("&msgId=5b0f3c1e"));
        assert!(qs.contains("&at=1790900041000"));
        assert!(!qs.contains("trailing"));
    }

    #[test]
    fn peer_source_target_routes_live_elsewhere_to_transcript_and_hosted_to_chat() {
        let src = PeerSourceInfo {
            session_id: "d7cd522c-97aa-4af7-8e30-8cecd23aa78e".into(),
            cwd: Some("/work/afrexim".into()),
            name: Some("afrexim-99".into()),
            live: true,
            hosted_here: false,
            workspace_id: None,
        };
        assert_eq!(
            peer_source_target(&src, Some("wks_a1b2c3d4e5f6")),
            Some(PeerSourceTarget::Transcript {
                href: "/wks_a1b2c3d4e5f6/sessions/d7cd522c-97aa-4af7-8e30-8cecd23aa78e?dir=%2Fwork%2Fafrexim".into(),
            })
        );
        // No workspace anywhere -> None.
        assert_eq!(peer_source_target(&src, None), None);

        // Hosted here in a workspace -> chat.
        let hosted = PeerSourceInfo {
            hosted_here: true,
            workspace_id: Some("wks_111111111111".into()),
            ..src.clone()
        };
        assert_eq!(
            peer_source_target(&hosted, Some("wks_a1b2c3d4e5f6")),
            Some(PeerSourceTarget::Chat {
                session_id: "d7cd522c-97aa-4af7-8e30-8cecd23aa78e".into(),
                workspace_id: "wks_111111111111".into(),
            })
        );

        // Exited in a workspace -> chat (safe to reopen).
        let exited = PeerSourceInfo {
            live: false,
            hosted_here: false,
            workspace_id: Some("wks_111111111111".into()),
            ..src
        };
        assert_eq!(
            peer_source_target(&exited, Some("wks_a1b2c3d4e5f6")),
            Some(PeerSourceTarget::Chat {
                session_id: "d7cd522c-97aa-4af7-8e30-8cecd23aa78e".into(),
                workspace_id: "wks_111111111111".into(),
            })
        );
    }

    #[test]
    fn tooltip_content_populates_metadata_and_status() {
        let src = PeerSourceInfo {
            session_id: "d7cd522c-97aa-4af7-8e30-8cecd23aa78e".into(),
            cwd: Some("/work/afrexim".into()),
            name: Some("afrexim-99".into()),
            live: true,
            hosted_here: false,
            workspace_id: None,
        };
        let tip = tooltip_content(
            "fallback",
            false,
            true,
            &PeerLookupState::Found(src),
            Some("wks_a1b2c3d4e5f6"),
        );
        assert_eq!(tip.heading, "Message from another session");
        assert_eq!(tip.sender, "afrexim-99");
        assert_eq!(tip.project.as_deref(), Some("afrexim"));
        assert_eq!(tip.session_short.as_deref(), Some("d7cd522c"));
        assert!(tip.status.contains("Running in another process"));
        assert_eq!(tip.toggle_hint, "Click the row to expand the full message.");
    }

    #[test]
    fn peer_source_reply_handles_found_null_and_http_error() {
        let ok = FetchOutcome::Response {
            status: 200,
            body: r#"{"source":{"sessionId":"s1","cwd":"/a/b","name":"n1","live":true,"hostedHere":false,"workspaceId":null}}"#.into(),
        };
        let parsed = peer_source_reply(&ok).unwrap().unwrap();
        assert_eq!(parsed.session_id, "s1");
        assert_eq!(parsed.cwd.as_deref(), Some("/a/b"));

        let missing = FetchOutcome::Response {
            status: 200,
            body: r#"{"source":null}"#.into(),
        };
        assert_eq!(peer_source_reply(&missing).unwrap(), None);

        let err = FetchOutcome::Response {
            status: 500,
            body: r#"{"error":"boom"}"#.into(),
        };
        assert!(peer_source_reply(&err).is_err());

        // GF355: a name cut in the middle of an emoji.
        let half = FetchOutcome::Response {
            status: 200,
            body: r#"{"source":{"sessionId":"s1","name":"n \ud83d","at":1e400}}"#.into(),
        };
        let parsed = peer_source_reply(&half).unwrap().unwrap();
        assert_eq!(parsed.name.as_deref(), Some("n \u{fffd}"));
    }
}
