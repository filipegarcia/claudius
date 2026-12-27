//! The session status card's rules (`StatusOverlay.tsx`, `/status`): the
//! rows it lists off the session (ChatSurface.tsx:3161-3178 passes them
//! from `useSession()`), the `/api/doctor/files` problem count & telemetry
//! notices (CC 2.1.327–2.1.328) and this project's MEMORY.md load-limit
//! line (CC 2.1.354), and the plan-mode model note for `opusplan` / `haiku`
//! (CC 2.1.329). [`crate::view::status::StatusOverlayView`] draws it.

use serde_json::Value as JsonValue;

use crate::data::Reply;

/// `<Overlay title="Session status" subtitle="/status" width={520}>`.
pub const TITLE: &str = "Session status";
pub const SUBTITLE: &str = "/status";
pub const WIDTH: f32 = 520.;

/// A missing id / model / cwd (StatusOverlay.tsx:65, :85, :87).
pub const NONE: &str = "—";
/// No account configured (StatusOverlay.tsx:79).
pub const AMBIENT: &str = "ambient environment";
/// Link target for the Problems row (StatusOverlay.tsx:185).
pub const DOCTOR_CONFIG_FILES_HREF: &str = "/doctor?section=config-files";
/// Link label for the Problems row (StatusOverlay.tsx:190).
pub const DOCTOR_LINK_LABEL: &str = "Open /doctor";

/// A `kind === "memory"` problem (CC 2.1.354, `StatusOverlay.tsx:74-84`):
/// a project's MEMORY.md over its 200-line or 25KB load limit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryProblem {
    /// `projectRoot`: the project the MEMORY.md belongs to.
    pub project_root: String,
    pub reason: String,
    /// `workspace.id`, when a string.
    pub workspace_id: Option<String>,
}

/// Parsed summary of `GET /api/doctor/files` (CC 2.1.327–2.1.328, 2.1.354).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigFileProblems {
    /// Total count of problems (broken agent/skill/keybinding files,
    /// telemetry, every project's MEMORY.md).
    pub count: usize,
    /// `reason` texts of `kind === "telemetry"` problems (e.g. OTEL exporter with no endpoint).
    pub notices: Vec<String>,
    /// The `kind === "memory"` problems with a string `reason` and
    /// `projectRoot`, every project's: [`memory_notices`] picks the
    /// session's own.
    pub memory: Vec<MemoryProblem>,
}

/// Parses `GET /api/doctor/files` (`StatusOverlay.tsx:63-86`). Returns `None`
/// on non-OK HTTP status or invalid JSON so the Problems row is omitted.
pub fn parse_doctor_files(reply: &Reply) -> Option<ConfigFileProblems> {
    if !reply.ok() {
        return None;
    }
    let val = reply.json().ok()?;
    let problems = val
        .get("problems")
        .and_then(JsonValue::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let notices = problems
        .iter()
        .filter_map(|p| {
            let obj = p.as_object()?;
            if obj.get("kind").and_then(JsonValue::as_str) == Some("telemetry") {
                obj.get("reason")
                    .and_then(JsonValue::as_str)
                    .map(str::to_owned)
            } else {
                None
            }
        })
        .collect();
    let memory = problems
        .iter()
        .filter_map(|p| {
            let obj = p.as_object()?;
            if obj.get("kind").and_then(JsonValue::as_str) != Some("memory") {
                return None;
            }
            Some(MemoryProblem {
                reason: obj.get("reason")?.as_str()?.to_owned(),
                project_root: obj.get("projectRoot")?.as_str()?.to_owned(),
                // `typeof p.workspace?.id === "string"`.
                workspace_id: obj
                    .get("workspace")
                    .and_then(|w| w.get("id"))
                    .and_then(JsonValue::as_str)
                    .map(str::to_owned),
            })
        })
        .collect();
    Some(ConfigFileProblems {
        count: problems.len(),
        notices,
        memory,
    })
}

/// `sameDir(a, b)` (`StatusOverlay.tsx:126`): the same directory, ignoring
/// trailing separators (a lone `/` stays).
pub fn same_dir(a: &str, b: &str) -> bool {
    let norm = |p: &str| -> String {
        // `p.length > 1`: a one-char path (`/`) is kept as is. (A string
        // of more bytes than UTF-16 units has a non-ASCII char, which no
        // trim takes off, so bytes count the same here.)
        if p.len() > 1 {
            p.trim_end_matches(['/', '\\']).to_owned()
        } else {
            p.to_owned()
        }
    };
    norm(a) == norm(b)
}

/// The MEMORY.md lines this session's card shows (`memoryNotices`,
/// `StatusOverlay.tsx:165-169`, CC 2.1.354): the session's own project's
/// only, by workspace id when the chat has one (right for a `/fork`
/// worktree too, whose cwd isn't the workspace root), else by directory.
/// The fetch covers every workspace; the count stays global.
pub fn memory_notices(
    memory: &[MemoryProblem],
    workspace_id: Option<&str>,
    cwd: Option<&str>,
) -> Vec<String> {
    let workspace_id = workspace_id.filter(|w| !w.is_empty());
    let cwd = cwd.filter(|c| !c.is_empty());
    memory
        .iter()
        .filter(|m| match workspace_id {
            Some(id) => m.workspace_id.as_deref() == Some(id),
            None => cwd.is_some_and(|c| same_dir(&m.project_root, c)),
        })
        .map(|m| m.reason.clone())
        .collect()
}

/// One row from `GET /api/sessions/<id>/model` (`StatusOverlay.tsx:87`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelCatalogRow {
    pub value: String,
    pub resolved_model: Option<String>,
}

/// Parses `GET /api/sessions/<id>/model` (`StatusOverlay.tsx:84-89`).
pub fn parse_model_catalog(reply: &Reply) -> Option<Vec<ModelCatalogRow>> {
    if !reply.ok() {
        return None;
    }
    let val = reply.json().ok()?;
    let models = val
        .get("models")
        .and_then(JsonValue::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let out = models
        .iter()
        .filter_map(|m| {
            let obj = m.as_object()?;
            let value = obj.get("value").and_then(JsonValue::as_str)?.to_owned();
            let resolved_model = obj
                .get("resolvedModel")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            Some(ModelCatalogRow {
                value,
                resolved_model,
            })
        })
        .collect();
    Some(out)
}

/// Plan-mode model descriptor (`lib/shared/model-recognition.ts:204-208`, CC 2.1.329).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanModeModel {
    /// `"opus"` or `"sonnet"`.
    pub family: &'static str,
    pub up_to_200k: bool,
}

/// `planModeModel(setting)` (`lib/shared/model-recognition.ts:204-208`):
/// `opusplan` / `opusplan[1m]` run plan-mode turns on Opus up to 200k tokens;
/// the bare `haiku` alias runs them on Sonnet.
pub fn plan_mode_model(setting: Option<&str>) -> Option<PlanModeModel> {
    match setting {
        Some("opusplan") | Some("opusplan[1m]") => Some(PlanModeModel {
            family: "opus",
            up_to_200k: true,
        }),
        Some("haiku") => Some(PlanModeModel {
            family: "sonnet",
            up_to_200k: false,
        }),
        _ => None,
    }
}

/// `canonicalModelId(raw)` (`lib/shared/advisor.ts`).
fn canonical_model_id(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_lowercase();
    let s = lower.as_bytes();
    let digits = |from: usize| {
        s[from.min(s.len())..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    for (at, _) in lower.match_indices("claude-") {
        let rest = &lower[at + 7..];
        let Some(family) = ["opus", "sonnet", "haiku", "fable", "mythos"]
            .into_iter()
            .find(|f| rest.starts_with(f) && rest[f.len()..].starts_with('-'))
        else {
            continue;
        };
        let major_at = at + 7 + family.len() + 1;
        let n = digits(major_at);
        if n == 0 {
            continue;
        }
        let major = &lower[major_at..major_at + n];
        let after = major_at + n;
        let minor = (matches!(s.get(after), Some(b'-' | b'.'))
            && s.get(after + 1).is_some_and(u8::is_ascii_digit)
            && !s.get(after + 2).is_some_and(u8::is_ascii_digit))
        .then(|| &lower[after + 1..after + 2]);
        return Some(match minor {
            Some(m) => format!("claude-{family}-{major}-{m}"),
            None => format!("claude-{family}-{major}"),
        });
    }
    None
}

/// `prettyModelName(id)` (`lib/shared/advisor.ts`): `"Opus 5.5"`, or the raw id.
pub fn pretty_model_name(id: &str) -> String {
    let Some(c) = canonical_model_id(id) else {
        return id.to_owned();
    };
    let mut parts = c["claude-".len()..].split('-');
    let family = parts.next().unwrap_or_default();
    let major = parts.next().unwrap_or_default();
    let minor = parts.next();
    let mut chars = family.chars();
    let cap: String = chars
        .next()
        .map(|f| f.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    match minor {
        Some(m) => format!("{cap} {major}.{m}"),
        None => format!("{cap} {major}"),
    }
}

/// `planModeNote(setting, models)` (`lib/shared/model-recognition.ts:216-223`,
/// CC 2.1.329): `"Opus 5.5 in plan mode, up to 200k tokens"` / `"Sonnet 5.5 in
/// plan mode"`, or `None`.
pub fn plan_mode_note(setting: Option<&str>, models: Option<&[ModelCatalogRow]>) -> Option<String> {
    let plan = plan_mode_model(setting)?;
    let candidates: &[&str] = if setting == Some("opusplan[1m]") {
        &["opus[1m]", "opus"]
    } else {
        &[plan.family]
    };
    let resolved = models.and_then(|list| {
        candidates.iter().find_map(|v| {
            list.iter()
                .find(|m| m.value == *v)
                .and_then(|m| m.resolved_model.as_deref())
                .filter(|s| !s.is_empty())
        })
    });
    let name = match resolved {
        Some(r) => pretty_model_name(r),
        None => {
            if plan.family == "opus" {
                "Opus".to_owned()
            } else {
                "Sonnet".to_owned()
            }
        }
    };
    Some(format!(
        "{name} in plan mode{}",
        if plan.up_to_200k {
            ", up to 200k tokens"
        } else {
            ""
        }
    ))
}

/// The signed-in account (`SessionReadyEvent.account`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub label: String,
    /// `driftFromActive.label`: the account the default moved to since.
    pub drift_to: Option<String>,
}

/// What ChatSurface hands the overlay (ChatSurface.tsx:3161-3178).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusFacts {
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    /// `workspaceId={activeWorkspaceId}` (CC 2.1.354): the chat's
    /// workspace, `None` for a customization's chat. Picks the session's
    /// own MEMORY.md problem ([`memory_notices`]).
    pub workspace_id: Option<String>,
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
            workspace_id: None,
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
    /// Model row with a plan-mode suffix (`opusplan`, `opusplan[1m]`, `haiku`;
    /// CC 2.1.329).
    Model {
        model: String,
        plan_note: String,
        /// True when `permission_mode == "plan"` (draws the note in accent).
        plan_active: bool,
    },
    /// Problems row (`GET /api/doctor/files`; CC 2.1.327–2.1.328): the
    /// count, the telemetry notices, then this project's MEMORY.md lines
    /// (CC 2.1.354).
    Problems {
        count: usize,
        notices: Vec<String>,
        memory: Vec<String>,
    },
}

/// One `<Row>`: the label (drawn upper-cased) and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: &'static str,
    pub value: Value,
}

/// The card's rows, in order (StatusOverlay.tsx:134-205), without fetched
/// extras (no Problems row, family-only plan-mode fallback).
pub fn rows(f: &StatusFacts) -> Vec<Row> {
    rows_with_extras(f, None, None)
}

/// The card's rows, including the fetched `/api/doctor/files` problems and
/// `/api/sessions/<id>/model` catalog when available.
pub fn rows_with_extras(
    f: &StatusFacts,
    problems: Option<&ConfigFileProblems>,
    catalog: Option<&[ModelCatalogRow]>,
) -> Vec<Row> {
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
    let model_text = or_none(&f.model);
    let model_value = match plan_mode_note(f.model.as_deref(), catalog) {
        Some(plan_note) => Value::Model {
            model: model_text,
            plan_note,
            plan_active: f.permission_mode == "plan",
        },
        None => Value::Code(model_text),
    };
    let mut out = vec![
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
            value: model_value,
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
    ];
    if let Some(p) = problems {
        out.push(Row {
            label: "Problems",
            value: Value::Problems {
                count: p.count,
                notices: p.notices.clone(),
                memory: memory_notices(&p.memory, f.workspace_id.as_deref(), f.cwd.as_deref()),
            },
        });
    }
    out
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
            workspace_id: Some("ws1".into()),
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
