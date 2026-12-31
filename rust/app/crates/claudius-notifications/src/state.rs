//! `NotificationsProvider`'s state, as pure rules:
//!
//! - [`Unread`] is its one canonical map (`byWorkspace`), updated only by a
//!   state with a newer `version` (`applyState` / `applyStates`); every
//!   badge reads it through a selector ([`Unread::counts`],
//!   [`Unread::total_unread`], [`Unread::per_session`],
//!   [`Unread::state_version`]), so the tile, the tab, the drawer header
//!   and the hamburger badges can't disagree.
//! - [`Recent`] is its `recent` buffer (the last 50 live rows, newest first:
//!   the OS feed), with the optimistic read flips of the actions.
//! - [`same_session_visible`] is the on-arrival auto-read gate: a row for
//!   the session the user is looking at is read as it arrives, except an
//!   actionable one (the agent is blocked on it; only the server's resolve
//!   path clears it).
//!
//! The Sessions page reads [`Unread::per_session`] of its own workspace too
//! (`claudius-app`'s `sessions::unread`, U15a1): one stream, one map.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::types::{NotificationRow, is_actionable_kind};

/// `RECENT_CAP`.
pub const RECENT_CAP: usize = 50;

/// One workspace's `WorkspaceUnreadState`.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceState {
    /// A JS number: `cur.version >= s.version` compares as one (an absent
    /// version is NaN, which every comparison fails).
    pub version: f64,
    pub total_unread: u32,
    pub per_session: BTreeMap<String, u32>,
}

/// A count as the badges read it: a number's whole part, at least 0 (`as`
/// saturates); anything else is none.
fn count(v: &Value) -> Option<u32> {
    v.as_f64().map(|n| n as u32)
}

/// The provider's `byWorkspace`, in the order its keys arrived (the order
/// `Object.keys` / `Object.entries` walk it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unread {
    by_workspace: Vec<(String, WorkspaceState)>,
}

impl Unread {
    /// `applyState(s)`: takes `s` unless the held state's version is at
    /// least as new. Whether it took it.
    pub fn apply(&mut self, state: &Value) -> bool {
        let Some(ws) = state.get("workspaceId").and_then(Value::as_str) else {
            return false;
        };
        let version = state
            .get("version")
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN);
        let held = self.by_workspace.iter().position(|(id, _)| id == ws);
        if let Some(i) = held
            && self.by_workspace[i].1.version >= version
        {
            return false;
        }
        let per_session = state
            .get("perSession")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), count(v)?)))
                    .collect()
            })
            .unwrap_or_default();
        let s = WorkspaceState {
            version,
            total_unread: state.get("totalUnread").and_then(count).unwrap_or(0),
            per_session,
        };
        match held {
            Some(i) => self.by_workspace[i].1 = s,
            None => self.by_workspace.push((ws.to_owned(), s)),
        }
        true
    }

    /// `applyStates(data.states)`: each state of the counts answer, gated on
    /// its own. Whether any was taken.
    pub fn apply_counts(&mut self, body: &Value) -> bool {
        let Some(states) = body.get("states").and_then(Value::as_object) else {
            return false;
        };
        let mut changed = false;
        for s in states.values() {
            changed |= self.apply(s);
        }
        changed
    }

    /// `counts`: each workspace's `totalUnread`.
    pub fn counts(&self) -> Vec<(String, u32)> {
        self.by_workspace
            .iter()
            .map(|(id, s)| (id.clone(), s.total_unread))
            .collect()
    }

    /// `counts[id] ?? 0`.
    pub fn count(&self, workspace_id: &str) -> u32 {
        self.by_workspace
            .iter()
            .find(|(id, _)| id == workspace_id)
            .map_or(0, |(_, s)| s.total_unread)
    }

    /// `totalUnread`: the sum across every workspace (the drawer header and
    /// the favicon).
    pub fn total_unread(&self) -> u32 {
        self.by_workspace
            .iter()
            .fold(0u32, |a, (_, s)| a.saturating_add(s.total_unread))
    }

    /// SideNav's hamburger badge: every workspace's unread but the active
    /// one's (`aggregateOtherWorkspaceUnread`).
    pub fn others_unread(&self, active: Option<&str>) -> u32 {
        self.by_workspace
            .iter()
            .filter(|(id, _)| Some(id.as_str()) != active)
            .fold(0u32, |a, (_, s)| a.saturating_add(s.total_unread))
    }

    /// `unreadBySessionByWorkspace[id] ?? {}` (`unreadBySession` for the
    /// active workspace).
    pub fn per_session(&self, workspace_id: &str) -> BTreeMap<String, u32> {
        self.by_workspace
            .iter()
            .find(|(id, _)| id == workspace_id)
            .map(|(_, s)| s.per_session.clone())
            .unwrap_or_default()
    }

    /// `stateVersion`: the sum of the versions, the drawer's refetch key.
    pub fn state_version(&self) -> f64 {
        self.by_workspace.iter().map(|(_, s)| s.version).sum()
    }

    /// The workspaces `markAll` clears: those with a count above 0.
    pub fn with_unread(&self) -> Vec<String> {
        self.by_workspace
            .iter()
            .filter(|(_, s)| s.total_unread > 0)
            .map(|(id, _)| id.clone())
            .collect()
    }
}

/// A stream message, as the provider's `onmessage` reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamEvent {
    /// `{type: "state", ...WorkspaceUnreadState}`: the envelope (its `type`
    /// is ignored by [`Unread::apply`]).
    State(Value),
    /// `{type: "notification", notification}`.
    Notification(Box<NotificationRow>),
}

/// A message's event; `None` for another type or a payload that doesn't
/// parse (the provider's `catch` ignores it).
pub fn stream_event(data: &str) -> Option<StreamEvent> {
    let v = claudius_agent::js::read(data).ok()?.value;
    match v.get("type").and_then(Value::as_str)? {
        "state" => Some(StreamEvent::State(v)),
        "notification" => NotificationRow::from_json(v.get("notification")?)
            .map(|r| StreamEvent::Notification(Box::new(r))),
        _ => None,
    }
}

/// The on-arrival auto-read gate (`sameSessionVisible`): an unread row for
/// the session the user is attending in the active workspace, unless the
/// agent is blocked on it.
pub fn same_session_visible(
    row: &NotificationRow,
    active_workspace: Option<&str>,
    active_session: Option<&str>,
    attending: bool,
) -> bool {
    row.unread()
        && row.session_id.is_some()
        && Some(row.workspace_id.as_str()) == active_workspace
        && row.session_id.as_deref() == active_session
        && attending
        && !is_actionable_kind(&row.kind)
}

/// The provider's `recent` buffer, newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recent {
    rows: Vec<NotificationRow>,
}

impl Recent {
    pub fn rows(&self) -> &[NotificationRow] {
        &self.rows
    }

    /// A live row: dropped when its id is held, else first (read at `read`
    /// when the gate read it on arrival), the buffer capped at
    /// [`RECENT_CAP`]. Whether it was added.
    pub fn push(&mut self, row: NotificationRow, read: Option<f64>) -> bool {
        if self.rows.iter().any(|r| r.id == row.id) {
            return false;
        }
        let mut row = row;
        if read.is_some() {
            row.read_at = read;
        }
        self.rows.insert(0, row);
        self.rows.truncate(RECENT_CAP);
        true
    }

    /// `markRead`'s flip: `readAt ?? now`.
    pub fn mark_read(&mut self, id: &str, now: f64) {
        for r in self.rows.iter_mut().filter(|r| r.id == id) {
            r.read_at.get_or_insert(now);
        }
    }

    /// `markAllRead(ws)`'s flip.
    pub fn mark_all(&mut self, workspace_id: &str, now: f64) {
        for r in self
            .rows
            .iter_mut()
            .filter(|r| r.workspace_id == workspace_id && r.unread())
        {
            r.read_at = Some(now);
        }
    }

    fn clearable(r: &NotificationRow, workspace_id: &str, session_id: &str) -> bool {
        r.session_id.as_deref() == Some(session_id)
            && r.workspace_id == workspace_id
            && r.unread()
            && !is_actionable_kind(&r.kind)
    }

    /// `markSessionRead`'s flip: the session's unread rows but the
    /// actionable ones.
    pub fn mark_session(&mut self, workspace_id: &str, session_id: &str, now: f64) {
        for r in self
            .rows
            .iter_mut()
            .filter(|r| Self::clearable(r, workspace_id, session_id))
        {
            r.read_at = Some(now);
        }
    }

    /// `recentClearableUnread`.
    pub fn has_clearable(&self, workspace_id: &str, session_id: &str) -> bool {
        self.rows
            .iter()
            .any(|r| Self::clearable(r, workspace_id, session_id))
    }
}

/// `markSessionRead`'s cheap exit: false when neither the state map nor
/// the buffer holds anything it would clear (an empty session id is none).
pub fn session_read_needed(
    unread: &Unread,
    recent: &Recent,
    workspace_id: &str,
    session_id: &str,
) -> bool {
    if session_id.is_empty() || workspace_id.is_empty() {
        return false;
    }
    let known = unread
        .per_session(workspace_id)
        .get(session_id)
        .copied()
        .unwrap_or(0);
    known != 0 || recent.has_clearable(workspace_id, session_id)
}

/// A badge's text: `n > 99 ? "99+" : n`.
pub fn badge_label(n: u32) -> String {
    if n > 99 { "99+".into() } else { n.to_string() }
}

/// The tab badge's label (`${n} unread notification${n === 1 ? "" : "s"}`).
pub fn tab_badge_title(n: u32) -> String {
    format!("{n} unread notification{}", if n == 1 { "" } else { "s" })
}

/// `notificationPath(row)` (lib/shared/notification-jump.ts): where a jump
/// lands. A finished run opens the Schedule page on its job's run
/// (`?job=&run=`, U15a4; the TS has no page per run).
pub fn pick_path(row: &NotificationRow) -> String {
    if row.kind == crate::types::SCHEDULED_RUN_FINISHED
        && let (Some(job), Some(run)) = (truthy(&row.job_id), truthy(&row.run_id))
    {
        return format!("/schedule?job={job}&run={run}");
    }
    match truthy(&row.session_id) {
        Some(s) => format!("/?session={s}"),
        None => "/".into(),
    }
}

fn truthy(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

/// What `jumpTo(row)` does, for the host to carry out.
#[derive(Clone, Debug, PartialEq)]
pub enum Jump {
    /// Another workspace: select it (`POST /api/workspaces/<id>/select`)
    /// and load `path` there (`window.location.assign`).
    Workspace { workspace: String, path: String },
    /// A finished scheduled run in this workspace: load `path`.
    Path(String),
    /// This workspace's session: its chat, from any page. The TS switches
    /// a chat of this workspace in place (`claudius:jump-to-session`) and
    /// `router.push`es to `/<id>?session=` from anywhere else (U21p6i15,
    /// U21p6i18); the host's route change does both.
    Session(String),
    /// A row with no target in this workspace: nothing.
    Nothing,
}

/// `jumpTo`'s branches (the mark-read it starts with is the caller's;
/// `notificationJump` in lib/shared/notification-jump.ts, less the page the
/// TS reads to pick in-place, `router.push` or `location.assign`).
pub fn jump_of(row: &NotificationRow, active_workspace: Option<&str>) -> Jump {
    let path = pick_path(row);
    if Some(row.workspace_id.as_str()) != active_workspace {
        return Jump::Workspace {
            workspace: row.workspace_id.clone(),
            path,
        };
    }
    if row.kind == crate::types::SCHEDULED_RUN_FINISHED
        && truthy(&row.job_id).is_some()
        && truthy(&row.run_id).is_some()
    {
        return Jump::Path(path);
    }
    match truthy(&row.session_id) {
        Some(s) => Jump::Session(s.to_owned()),
        None => Jump::Nothing,
    }
}
