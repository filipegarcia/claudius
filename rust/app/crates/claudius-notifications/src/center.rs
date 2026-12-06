//! `useNotificationCenter` and `NotificationsDrawer`'s own state, as pure
//! rules: the drawer's list (`GET /api/notifications?workspace=all&limit=50
//! &unreadOnly=1`, refetched on every state tick and on open), whether it
//! is open, which peeked rows are expanded, and how each row reads.

use std::collections::{BTreeMap, HashSet};

use claudius_agent::js;

use crate::types::{NotificationRow, is_actionable_kind, kind_icon};

/// The drawer's request (`workspace=all`, the single global inbox).
pub const LIST_URL: &str = "/api/notifications?workspace=all&limit=50&unreadOnly=1";

/// `peekTextLikelyTruncated`'s threshold (UTF-16 units).
pub const PEEK_EXPAND_AT: usize = 60;

pub const TITLE: &str = "Notifications";
pub const MARK_ALL: &str = "Mark all read";
pub const MARK_READ: &str = "Mark read";
pub const LOADING: &str = "Loading\u{2026}";
pub const CAUGHT_UP: &str = "You're all caught up.";
pub const PERMISSION_OFF: &str = "Browser notifications are off.";
pub const TURN_ON: &str = "Turn on";
pub const PERMISSION_BLOCKED: &str = "Browser notifications are blocked in this browser's site settings. The in-app inbox still works.";

/// The drawer's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Center {
    /// `items`: the server's unread rows, newest first.
    pub items: Vec<NotificationRow>,
    pub loading: bool,
    /// The last fetch's error (the drawer doesn't show it: a failed fetch
    /// keeps the rows it had).
    pub error: Option<String>,
    pub open: bool,
    expanded: HashSet<String>,
}

/// What the list area shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// `center.loading && visibleItems.length === 0`.
    Loading,
    /// No rows: "You're all caught up."
    Empty,
    List,
}

/// How one row reads (`NotificationRowItem`).
#[derive(Clone, Debug, PartialEq)]
pub struct RowModel {
    pub id: String,
    pub kind: String,
    /// The lucide name (`KindIcon`).
    pub icon: &'static str,
    pub unread: bool,
    /// The blocked-session peek: an unread actionable row with a body leads
    /// with the question itself.
    pub peek: bool,
    pub primary: String,
    /// The second line (`line-clamp-2`): the title under a peek, else the
    /// body when there is one.
    pub secondary: Option<String>,
    /// "waiting 3m" under a peek, else "5m ago".
    pub clock: String,
    /// `peekTextLikelyTruncated`: the ▸ / ▾ toggle shows.
    pub expandable: bool,
    pub expanded: bool,
    /// The row's workspace name when it isn't the active one.
    pub workspace_label: Option<String>,
}

impl Center {
    /// The list fetch's answer: the rows and no error, or the error (the
    /// rows kept). Either way loading ends (`finally`).
    pub fn listed(&mut self, result: Result<Vec<NotificationRow>, String>) {
        match result {
            Ok(items) => {
                self.items = items;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
    }

    /// `refresh()`: loading until the refetch answers.
    pub fn refresh(&mut self) {
        self.loading = true;
    }

    /// The trigger: opens (and then refreshes) or closes. Whether it is now
    /// open.
    pub fn toggle(&mut self) -> bool {
        self.open = !self.open;
        if self.open {
            self.refresh();
        }
        self.open
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// `markRowRead(id)`'s lookup: the row's workspace, `None` when the
    /// list doesn't hold it (then nothing is sent).
    pub fn workspace_of(&self, id: &str) -> Option<String> {
        self.items
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.workspace_id.clone())
    }

    /// After the row's read answered: it leaves the list.
    pub fn removed(&mut self, id: &str) {
        self.items.retain(|r| r.id != id);
    }

    /// After "Mark all read" answered: the list empties.
    pub fn cleared(&mut self) {
        self.items.clear();
    }

    /// A peeked row's ▸ / ▾.
    pub fn toggle_expanded(&mut self, id: &str) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id.to_owned());
        }
    }

    pub fn is_expanded(&self, id: &str) -> bool {
        self.expanded.contains(id)
    }

    pub fn body(&self) -> Body {
        if self.items.is_empty() {
            if self.loading {
                Body::Loading
            } else {
                Body::Empty
            }
        } else {
            Body::List
        }
    }

    /// The rows as drawn, at `now` (epoch ms).
    pub fn rows(
        &self,
        now: f64,
        active_workspace: Option<&str>,
        names: &BTreeMap<String, String>,
    ) -> Vec<RowModel> {
        self.items
            .iter()
            .map(|r| row_model(r, now, active_workspace, names, self.is_expanded(&r.id)))
            .collect()
    }
}

/// One row as `NotificationRowItem` draws it.
pub fn row_model(
    row: &NotificationRow,
    now: f64,
    active_workspace: Option<&str>,
    names: &BTreeMap<String, String>,
    expanded: bool,
) -> RowModel {
    let unread = row.unread();
    let body = row.body_text();
    let peek = unread && is_actionable_kind(&row.kind) && body.is_some();
    let expandable = peek && body.is_some_and(|b| b.encode_utf16().count() > PEEK_EXPAND_AT);
    let (primary, secondary) = if peek {
        (body.unwrap_or_default().to_owned(), Some(row.title.clone()))
    } else {
        (row.title.clone(), body.map(str::to_owned))
    };
    let clock = if peek {
        format!("waiting {}", format_waiting(now, row.created_at))
    } else {
        format_relative(now, row.created_at)
    };
    let workspace_label = (Some(row.workspace_id.as_str()) != active_workspace)
        .then(|| names.get(&row.workspace_id).cloned())
        .flatten();
    RowModel {
        id: row.id.clone(),
        kind: row.kind.clone(),
        icon: kind_icon(&row.kind),
        unread,
        peek,
        primary,
        secondary,
        clock,
        expandable,
        expanded,
        workspace_label,
    }
}

/// `String(Math.floor(x))` (`js::number_to_string` writes NaN as JSON's
/// `null`; a template literal writes `NaN`).
fn floor(x: f64) -> String {
    if x.is_nan() {
        "NaN".into()
    } else if x.is_infinite() {
        if x > 0. { "Infinity" } else { "-Infinity" }.into()
    } else {
        js::number_to_string(x.floor())
    }
}

/// `formatRelative(ts)`.
pub fn format_relative(now: f64, ts: f64) -> String {
    let delta = now - ts;
    if delta < 60_000. {
        "just now".into()
    } else if delta < 3_600_000. {
        format!("{}m ago", floor(delta / 60_000.))
    } else if delta < 86_400_000. {
        format!("{}h ago", floor(delta / 3_600_000.))
    } else {
        format!("{}d ago", floor(delta / 86_400_000.))
    }
}

/// `formatWaiting(ts)`: the same buckets, as an ongoing wait.
pub fn format_waiting(now: f64, ts: f64) -> String {
    let delta = now - ts;
    if delta < 60_000. {
        "<1m".into()
    } else if delta < 3_600_000. {
        format!("{}m", floor(delta / 60_000.))
    } else if delta < 86_400_000. {
        format!("{}h", floor(delta / 3_600_000.))
    } else {
        format!("{}d", floor(delta / 86_400_000.))
    }
}

/// The trigger's `title`.
pub fn title_attr(unread: u32) -> String {
    if unread > 0 {
        format!("{unread} unread notifications")
    } else {
        TITLE.into()
    }
}
