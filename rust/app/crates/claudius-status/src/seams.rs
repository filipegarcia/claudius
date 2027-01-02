//! The status line's seams (U09c) as data, each rule citing its TS line:
//! the done time's clock settings (`lib/shared/time-format.ts`,
//! `formatClockTime`), the workspace chip and its switcher
//! (`StatusLine.tsx`'s `WorkspaceChip`, `useWorkspaces().select`), the
//! session picker (`SessionPicker.tsx`, ChatSurface's `pickerSessions`),
//! the agent picker's menu (`StatusLine.tsx`'s `AgentPicker`), the focus
//! toggle and copy session ID. The notification menu is [`crate::notify`],
//! the verbosity selector [`crate::verbose`]. No GPUI.

use claudius_agent::js;
use claudius_client::effect::FetchOutcome;
use claudius_core::js_string;
use serde_json::Value;

// ------------------------------------------------------------- the clock

pub use claudius_chat::clock::{
    ClockOptions, HourCycle, clock_text, format_clock_time, is_valid_time_zone,
    resolve_clock_options, time_zone,
};

// ------------------------------------------------------ the workspace chip

/// A workspace's mark (`WorkspaceIcon.tsx`), drawn at 16 px.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// `workspace.icon.letter || name.charAt(0).toUpperCase() || "?"` on
    /// `icon.color`.
    Letter { letter: String, color: String },
    /// A customization: the wand on the letter icon's color, else the
    /// accent (`None`).
    Wand { color: Option<String> },
    /// An uploaded image (`/api/workspaces/<id>/icon`), the letter on the
    /// accent until the host has it.
    Image { letter: String },
}

/// A workspace as the chip and its menu read it (`Workspace`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub mark: Mark,
    /// `workspace.defaults` (the notification and verbosity prefs).
    pub defaults: Value,
}

/// The chip's tooltip (StatusLine.tsx:766).
pub fn workspace_title(w: &WorkspaceEntry) -> String {
    format!(
        "Workspace: {}\n{}\n\nClick to switch workspace.",
        w.name, w.root_path
    )
}

/// The switcher's heading (StatusLine.tsx:788).
pub const WORKSPACE_MENU_HEADER: &str = "Switch workspace";

/// A row of the switcher.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRow {
    pub entry: WorkspaceEntry,
    /// `w.id === (activeId ?? workspace.id)`: checked, and a click only
    /// closes the menu.
    pub active: bool,
}

/// The switcher's rows (StatusLine.tsx:791): every workspace, the active
/// one (`activeId`, else the chip's) checked.
pub fn workspace_rows(
    items: &[WorkspaceEntry],
    active_id: Option<&str>,
    workspace: &WorkspaceEntry,
) -> Vec<WorkspaceRow> {
    let active = active_id.unwrap_or(&workspace.id);
    items
        .iter()
        .map(|w| WorkspaceRow {
            entry: w.clone(),
            active: w.id == active,
        })
        .collect()
}

/// Where `select(id, route)` lands (useWorkspaces.ts:164): `route` as is
/// when it already starts with `/<id>` (a plain prefix test), else under
/// the workspace (`/` is its root).
pub fn select_target(id: &str, route: &str) -> String {
    if route.starts_with(&format!("/{id}")) {
        route.to_owned()
    } else if route == "/" {
        format!("/{id}")
    } else {
        format!("/{id}{route}")
    }
}

/// The chip's switch target (StatusLine.tsx:801): `select(w.id,
/// "/workspace")`.
pub fn workspace_switch_url(id: &str) -> String {
    select_target(id, "/workspace")
}

// ------------------------------------------------------- the session picker

/// The picker's trigger (SessionPicker.tsx:61): `Session <first 8 UTF-16
/// units>`, or an em dash with no session.
pub fn session_label(current: Option<&str>) -> String {
    match current.filter(|c| !c.is_empty()) {
        Some(c) => format!("Session {}", slice16(c, 8)),
        None => "\u{2014}".into(),
    }
}

/// The trigger's tooltip (SessionPicker.tsx:72).
pub fn session_title(current: Option<&str>) -> String {
    match current.filter(|c| !c.is_empty()) {
        Some(c) => format!("Session {c}"),
        None => "Switch session".into(),
    }
}

/// `s.slice(0, n)` in UTF-16 units.
fn slice16(s: &str, n: usize) -> String {
    let u = js_string::units(s);
    js_string::from_units(&u[..u.len().min(n)])
}

/// `cwdBasename(cwd)` (SessionPicker.tsx:157): the last non-empty
/// segment, else the path as is.
pub fn cwd_basename(cwd: &str) -> String {
    cwd.split('/')
        .rfind(|s| !s.is_empty())
        .unwrap_or(cwd)
        .to_owned()
}

/// `pickerSessions` (ChatSurface.tsx:2274): the sessions in the
/// workspace's root, and the bound one wherever it is; none without a
/// root.
pub fn picker_sessions(
    sessions: &[Value],
    session_id: Option<&str>,
    context_root: Option<&str>,
) -> Vec<Value> {
    let Some(root) = context_root.filter(|r| !r.is_empty()) else {
        return Vec::new();
    };
    sessions
        .iter()
        .filter(|s| {
            s.get("cwd").and_then(Value::as_str) == Some(root)
                || (session_id.is_some() && s.get("id").and_then(Value::as_str) == session_id)
        })
        .cloned()
        .collect()
}

/// A row of the session picker (SessionPicker.tsx:96).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub id: String,
    /// `s.title?.trim()`, `None` for the italic "Untitled".
    pub title: Option<String>,
    /// `<id8> · <cwd basename> · <model> · <account>`.
    pub meta: String,
    /// The bound session: highlighted with a dot; a click only closes.
    pub active: bool,
}

/// The picker's rows. The account label shows with two or more accounts
/// configured.
pub fn session_rows(
    sessions: &[Value],
    current: Option<&str>,
    accounts_configured: f64,
) -> Vec<SessionRow> {
    let show_accounts = accounts_configured > 1.0;
    sessions
        .iter()
        .map(|s| {
            let id = js::to_string(s.get("id"));
            let field = |k: &str| s.get(k).filter(|v| js::truthy(v));
            let mut meta = slice16(&id, 8);
            if let Some(cwd) = field("cwd").and_then(Value::as_str) {
                meta.push_str(&format!(" \u{b7} {}", cwd_basename(cwd)));
            }
            if let Some(m) = field("model") {
                meta.push_str(&format!(" \u{b7} {}", js::to_string(Some(m))));
            }
            if show_accounts && let Some(a) = field("accountLabel") {
                meta.push_str(&format!(" \u{b7} {}", js::to_string(Some(a))));
            }
            let title = s
                .get("title")
                .and_then(Value::as_str)
                .map(js::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned);
            SessionRow {
                active: current == Some(id.as_str()),
                id,
                title,
                meta,
            }
        })
        .collect()
}

/// The picker's heading (SessionPicker.tsx:85).
pub fn sessions_header(n: usize) -> String {
    format!("Sessions ({n})")
}

/// "View all sessions"' link (SessionPicker.tsx:140).
pub const ALL_SESSIONS_URL: &str = "/sessions";

// ------------------------------------------------------- the agent picker

/// An agent the menu lists (`AgentEntry`, StatusLine.tsx:937).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEntry {
    pub name: String,
    /// Shown when truthy.
    pub description: Option<String>,
    pub model: Option<String>,
}

/// The agent list's request (StatusLine.tsx:983):
/// `/api/sessions/<encodeURIComponent(id)>/agents`, none without a session.
pub fn agents_url(session_id: Option<&str>) -> Option<String> {
    let id = session_id.filter(|s| !s.is_empty())?;
    Some(format!(
        "/api/sessions/{}/agents",
        js_string::encode_uri_component(id)?
    ))
}

/// The reply (StatusLine.tsx:984): `r.ok ? r.json() : null`, then
/// `d?.agents ?? []`; a failed fetch or a body that isn't JSON lists none.
/// A list that isn't an array lists none (the TS's `.map` would throw).
pub fn agents_from(outcome: &FetchOutcome) -> Vec<AgentEntry> {
    let FetchOutcome::Response { body, .. } = outcome else {
        return Vec::new();
    };
    if !outcome.ok() {
        return Vec::new();
    }
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    let Ok(d) = js_string::parse(text) else {
        return Vec::new();
    };
    let opt = |a: &Value, k: &str| {
        a.get(k)
            .filter(|v| js::truthy(v))
            .map(|v| js::to_string(Some(v)))
    };
    js::prop(Some(&d), "agents")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|a| AgentEntry {
                    name: js::to_string(a.get("name")),
                    description: opt(a, "description"),
                    model: opt(a, "model"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The menu's heading (StatusLine.tsx:1020).
pub const AGENT_MENU_HEADER: &str = "Switch main-thread agent";
/// The reset row (StatusLine.tsx:1041).
pub const AGENT_DEFAULT_LABEL: &str = "General purpose (default)";
pub const AGENT_DEFAULT_NOTE: &str = "Reset to the default Claude Code agent";
/// While the list loads (StatusLine.tsx:1046).
pub const AGENTS_LOADING: &str = "Loading agents\u{2026}";
/// An empty list (StatusLine.tsx:1083).
pub const AGENTS_NONE: &str = "No additional agents found for this session.";

/// Which row is checked: the reset row for the default agent (`null`),
/// else the agent of that name.
pub fn agent_checked(current: Option<&str>, row: Option<&str>) -> bool {
    current == row
}

// ------------------------------------------------- focus and copy session ID

/// `FocusLevel` (useFocusMode.ts:24).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Off,
    Focus,
    Zen,
}

impl Focus {
    /// `data-focus-level`.
    pub fn as_str(self) -> &'static str {
        match self {
            Focus::Off => "off",
            Focus::Focus => "focus",
            Focus::Zen => "zen",
        }
    }

    /// The toggle's tooltip (StatusLine.tsx:640).
    pub fn title(self) -> &'static str {
        match self {
            Focus::Off => {
                "Focus mode \u{2014} hide the nav rail & activity panel and switch chat to ultra-compact (\u{2318}.)"
            }
            Focus::Focus => {
                "Zen mode \u{2014} also hide the workspace rail and every other header control (\u{2318}.)"
            }
            Focus::Zen => {
                "Exit Zen mode \u{2014} restore the full UI and your chat verbosity (\u{2318}.)"
            }
        }
    }

    /// The toggle's label (StatusLine.tsx:658): always shown in zen (the
    /// only control left), else on a wide row.
    pub fn label(self) -> &'static str {
        if self == Focus::Zen {
            "Zen Mode"
        } else {
            "Focus"
        }
    }

    /// Highlighted (`aria-pressed`) while not off.
    pub fn pressed(self) -> bool {
        self != Focus::Off
    }
}

/// How long "Copied" shows (StatusLine.tsx:1098).
pub const COPIED_MS: u64 = 1_500;

/// Copy session ID's tooltip (StatusLine.tsx:1104).
pub fn copy_title(session_id: &str) -> String {
    format!("Copy session ID: {session_id}")
}

/// Its label (StatusLine.tsx:1121).
pub fn copy_label(copied: bool) -> &'static str {
    if copied { "Copied" } else { "Copy session ID" }
}
