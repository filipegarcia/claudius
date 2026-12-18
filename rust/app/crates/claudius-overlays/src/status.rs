//! The session status card's rules (`StatusOverlay.tsx`, `/status`): the
//! rows it lists off the session (ChatSurface.tsx:3055-3071 passes them
//! from `useSession()`; nothing is fetched or polled) and the session's
//! "kind". [`crate::view::status::StatusOverlayView`] draws it.

/// `<Overlay title="Session status" subtitle="/status" width={520}>`.
pub const TITLE: &str = "Session status";
pub const SUBTITLE: &str = "/status";
pub const WIDTH: f32 = 520.;

/// A missing id / model / cwd (StatusOverlay.tsx:65, :85, :87).
pub const NONE: &str = "—";
/// No account configured (StatusOverlay.tsx:79).
pub const AMBIENT: &str = "ambient environment";

/// The signed-in account (`SessionReadyEvent.account`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub label: String,
    /// `driftFromActive.label`: the account the default moved to since.
    pub drift_to: Option<String>,
}

/// What ChatSurface hands the overlay (ChatSurface.tsx:3056-3070).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusFacts {
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub permission_mode: String,
    pub ready: bool,
    pub pending: bool,
    /// `toolCount={0}`: ChatSurface always passes 0.
    pub tool_count: usize,
    pub agent_count: usize,
    pub skill_count: usize,
    pub slash_count: usize,
    pub main_agent: Option<String>,
    /// `worktreeBadge(agentCwd, cwd)` is set: the agent works in a git
    /// worktree (the host has the badge rule, claudius-status's
    /// `line::worktree_badge`).
    pub worktree: bool,
    pub account: Option<Account>,
}

impl Default for StatusFacts {
    /// A chat with no session yet: `useSession()`'s initial state
    /// (`permissionMode` "default", not ready).
    fn default() -> Self {
        StatusFacts {
            session_id: None,
            cwd: None,
            model: None,
            permission_mode: "default".into(),
            ready: false,
            pending: false,
            tool_count: 0,
            agent_count: 0,
            skill_count: 0,
            slash_count: 0,
            main_agent: None,
            worktree: false,
            account: None,
        }
    }
}

/// `sessionKindLabel(mainAgent, cwd, agentCwd)` (StatusOverlay.tsx:39-44):
/// the named agent (quoted) or "interactive", then "worktree" when the
/// agent left the session root. An empty agent name is falsy.
pub fn session_kind_label(main_agent: Option<&str>, worktree: bool) -> String {
    let mut parts = vec![match main_agent.filter(|a| !a.is_empty()) {
        Some(a) => format!("agent “{a}”"),
        None => "interactive".to_owned(),
    }];
    if worktree {
        parts.push("worktree".to_owned());
    }
    parts.join(" · ")
}

/// The State row (StatusOverlay.tsx:84).
pub fn state_label(ready: bool, pending: bool) -> &'static str {
    if !ready {
        "starting"
    } else if pending {
        "working"
    } else {
        "idle"
    }
}

/// The Capabilities row (StatusOverlay.tsx:90).
pub fn capabilities(f: &StatusFacts) -> String {
    format!(
        "{} tools · {} slash commands · {} agents · {} skills",
        f.tool_count, f.slash_count, f.agent_count, f.skill_count
    )
}

/// How a row's value is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Plain text.
    Text(String),
    /// `<code className="font-mono">`.
    Code(String),
    /// The account: its label, and the drift note in muted text
    /// (`(switched default to “…”)`).
    Account { label: String, note: Option<String> },
    /// Muted text (no account).
    Muted(String),
}

/// One `<Row>`: the label (drawn upper-cased) and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: &'static str,
    pub value: Value,
}

/// The card's rows, in order (StatusOverlay.tsx:65-91).
pub fn rows(f: &StatusFacts) -> Vec<Row> {
    let or_none = |v: &Option<String>| v.clone().unwrap_or_else(|| NONE.to_owned());
    let account = match &f.account {
        Some(a) => Value::Account {
            label: a.label.clone(),
            note: a
                .drift_to
                .as_ref()
                .map(|d| format!("(switched default to “{d}”)")),
        },
        None => Value::Muted(AMBIENT.to_owned()),
    };
    vec![
        Row {
            label: "Session id",
            value: Value::Code(or_none(&f.session_id)),
        },
        Row {
            label: "Account",
            value: account,
        },
        Row {
            label: "Kind",
            value: Value::Text(session_kind_label(f.main_agent.as_deref(), f.worktree)),
        },
        Row {
            label: "State",
            value: Value::Text(state_label(f.ready, f.pending).to_owned()),
        },
        Row {
            label: "Model",
            value: Value::Code(or_none(&f.model)),
        },
        Row {
            label: "Permission mode",
            value: Value::Code(f.permission_mode.clone()),
        },
        Row {
            label: "Working directory",
            value: Value::Code(or_none(&f.cwd)),
        },
        Row {
            label: "Capabilities",
            value: Value::Text(capabilities(f)),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_kind_label_names_the_agent_and_the_worktree() {
        // StatusOverlay.tsx:39-44.
        assert_eq!(session_kind_label(None, false), "interactive");
        assert_eq!(session_kind_label(Some(""), false), "interactive");
        assert_eq!(
            session_kind_label(Some("reviewer"), false),
            "agent “reviewer”"
        );
        assert_eq!(session_kind_label(None, true), "interactive · worktree");
        assert_eq!(session_kind_label(Some("a"), true), "agent “a” · worktree");
    }

    #[test]
    fn state_label_is_starting_then_working_or_idle() {
        // StatusOverlay.tsx:84.
        assert_eq!(state_label(false, true), "starting");
        assert_eq!(state_label(false, false), "starting");
        assert_eq!(state_label(true, true), "working");
        assert_eq!(state_label(true, false), "idle");
    }

    #[test]
    fn the_rows_are_status_overlay_tsx_s_in_order() {
        let f = StatusFacts {
            session_id: Some("3f9c".into()),
            cwd: Some("/demo".into()),
            model: Some("claude-opus-4-5".into()),
            permission_mode: "acceptEdits".into(),
            ready: true,
            pending: false,
            tool_count: 0,
            agent_count: 2,
            skill_count: 3,
            slash_count: 41,
            main_agent: None,
            worktree: false,
            account: Some(Account {
                label: "Work".into(),
                drift_to: Some("Personal".into()),
            }),
        };
        let r = rows(&f);
        assert_eq!(
            r.iter().map(|r| r.label).collect::<Vec<_>>(),
            [
                "Session id",
                "Account",
                "Kind",
                "State",
                "Model",
                "Permission mode",
                "Working directory",
                "Capabilities"
            ]
        );
        assert_eq!(r[0].value, Value::Code("3f9c".into()));
        assert_eq!(
            r[1].value,
            Value::Account {
                label: "Work".into(),
                note: Some("(switched default to “Personal”)".into())
            }
        );
        assert_eq!(r[2].value, Value::Text("interactive".into()));
        assert_eq!(r[3].value, Value::Text("idle".into()));
        assert_eq!(r[4].value, Value::Code("claude-opus-4-5".into()));
        assert_eq!(r[5].value, Value::Code("acceptEdits".into()));
        assert_eq!(r[6].value, Value::Code("/demo".into()));
        assert_eq!(
            r[7].value,
            Value::Text("0 tools · 41 slash commands · 2 agents · 3 skills".into())
        );
    }

    #[test]
    fn a_chat_with_no_session_shows_dashes_and_the_ambient_account() {
        // `sessionId ?? "—"`, `model ?? "—"`, `cwd ?? "—"`, no account.
        let r = rows(&StatusFacts::default());
        assert_eq!(r[0].value, Value::Code(NONE.into()));
        assert_eq!(r[1].value, Value::Muted(AMBIENT.into()));
        assert_eq!(r[3].value, Value::Text("starting".into()));
        assert_eq!(r[4].value, Value::Code(NONE.into()));
        assert_eq!(r[5].value, Value::Code("default".into()));
        assert_eq!(r[6].value, Value::Code(NONE.into()));
        // An account without drift: just its label.
        let f = StatusFacts {
            account: Some(Account {
                label: "Me".into(),
                drift_to: None,
            }),
            // `??` keeps an empty id.
            session_id: Some(String::new()),
            ..StatusFacts::default()
        };
        let r = rows(&f);
        assert_eq!(r[0].value, Value::Code(String::new()));
        assert_eq!(
            r[1].value,
            Value::Account {
                label: "Me".into(),
                note: None
            }
        );
    }
}
