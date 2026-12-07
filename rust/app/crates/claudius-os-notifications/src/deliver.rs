//! What reaches the OS and what a click does, over the [`Desktop`] trait.
//!
//! - [`Prefs`] is the active workspace's `defaults.notifications` as
//!   `useNotifications` reads it: `enabled` (`prefs?.enabled !== false`)
//!   and `onClick` (`prefs?.onClick ?? "jump"`).
//! - [`OsDelivery`] is U15a's [`OsNotifier`]: `useNotifications.notify` (the
//!   gate, the row stashed by session, the bridge's `notifications.show`)
//!   and the main process's handler (`notification:show`: a [`Toast`] with
//!   the title, the body and `silent: false`); `test` is
//!   `sendTestNotification`'s desktop path.
//! - [`OsDelivery::clicked`] is the click: the main process raises the
//!   window (the shell's), then the renderer's `notification:click`
//!   handler jumps to the most recent row of the toast's session, if the
//!   workspace's `onClick` is `"jump"`.
//! - [`OsDelivery::set_badge_count`] is `useFaviconBadge`'s
//!   `badge.set(totalUnread)` and Electron's `app.setBadgeCount(n)`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use claudius_notifications::os::{
    DeliverGate, DeliverInputs, NotifyState, OsNotifier, should_deliver_os_notification,
};
use claudius_notifications::types::NotificationRow;
use serde_json::Value;

use crate::badge::dock_label;

/// One OS notification, as the main process builds it (`new
/// Notification({title, body, silent})`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    /// The platform's identity for it (a newer toast with the same tag
    /// replaces it); it carries the session back on a click ([`tag`]).
    pub tag: String,
    pub title: String,
    pub body: String,
    /// `silent === true`: no sound. The renderer never sends one, so every
    /// toast plays the default sound.
    pub silent: bool,
}

/// The platform: where toasts and the dock badge go. Kept thin: everything
/// above it is [`OsDelivery`]'s.
pub trait Desktop: Send + Sync + 'static {
    /// Shows a toast (`notif.show()`).
    fn post(&self, toast: &Toast);
    /// The dock tile's badge label (`dockTile.badgeLabel`); empty hides it.
    fn set_badge(&self, label: &str);
}

/// The active workspace's notification prefs, as `useNotifications` reads
/// `workspace?.defaults?.notifications`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// `prefs?.enabled !== false`: only an explicit `false` turns toasts
    /// off (an absent pref, or no workspace, is on).
    pub enabled: bool,
    /// `onClick === "jump"`, with `onClick = prefs?.onClick ?? "jump"`: an
    /// absent or null pref jumps; anything but the string `"jump"` (as
    /// `"dismiss"`) doesn't.
    pub jump_on_click: bool,
}

impl Default for Prefs {
    /// No workspace: on, and a click jumps.
    fn default() -> Self {
        Prefs {
            enabled: true,
            jump_on_click: true,
        }
    }
}

impl Prefs {
    /// From a workspace's `defaults` (`None`: no workspace, or no
    /// defaults). JS's optional chaining: a field of a non-object is
    /// absent.
    pub fn of_defaults(defaults: Option<&Value>) -> Prefs {
        let prefs = defaults.and_then(|d| d.get("notifications"));
        let field = |k: &str| prefs.and_then(|p| p.get(k)).filter(|v| !v.is_null());
        Prefs {
            enabled: field("enabled") != Some(&Value::Bool(false)),
            jump_on_click: field("onClick").is_none_or(|v| v.as_str() == Some("jump")),
        }
    }
}

/// A toast's tag: its session (empty for none), a `/`, then the key that
/// makes it unique (the row's id, or the test's). Session ids never hold a
/// `/`, so the first one splits them back ([`session_of_tag`]).
pub fn tag(session: Option<&str>, key: &str) -> String {
    format!("{}/{key}", session.unwrap_or_default())
}

/// The session a toast's tag carries (`None`: no session, or not one of
/// ours).
pub fn session_of_tag(tag: &str) -> Option<&str> {
    tag.split_once('/')
        .map(|(s, _)| s)
        .filter(|s| !s.is_empty())
}

/// What a toast's click does.
#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    /// Raise the window (`restore()` if minimized, `show()`, `focus()`):
    /// always, whatever the prefs.
    pub raise: bool,
    /// The row `onJump` gets (`jumpTo`: read it, then go to it): the most
    /// recent row notified for the toast's session, when the workspace
    /// jumps on click.
    pub jump: Option<NotificationRow>,
}

#[derive(Default)]
struct Inner {
    prefs: Prefs,
    /// `lastNotifiedRef`: the most recent row toasted per session.
    last_notified: HashMap<String, NotificationRow>,
    /// The test toasts so far (their tags' keys).
    tests: u64,
    /// The count the dock shows (`None` until the first set).
    badge: Option<u32>,
}

/// OS notifications and the dock badge over a [`Desktop`] (U15a's
/// [`OsNotifier`]).
pub struct OsDelivery {
    desktop: Arc<dyn Desktop>,
    /// Tells this run's test tags from an earlier run's (a toast stays in
    /// Notification Center after the app quits; the same tag would replace
    /// it).
    run: String,
    inner: Mutex<Inner>,
}

impl OsDelivery {
    /// Over `desktop`; `run` keeps this run's test tags apart from an
    /// earlier run's (the epoch ms at start).
    pub fn new(desktop: Arc<dyn Desktop>, run: impl Into<String>) -> Self {
        OsDelivery {
            desktop,
            run: run.into(),
            inner: Mutex::default(),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The active workspace's prefs (read on every render, as the hook's).
    pub fn set_prefs(&self, prefs: Prefs) {
        self.inner().prefs = prefs;
    }

    pub fn prefs(&self) -> Prefs {
        self.inner().prefs
    }

    /// A toast's click, by its tag.
    pub fn clicked(&self, tag: &str) -> Click {
        let inner = self.inner();
        let jump = if inner.prefs.jump_on_click {
            session_of_tag(tag).and_then(|s| inner.last_notified.get(s).cloned())
        } else {
            None
        };
        Click { raise: true, jump }
    }

    /// `badge.set(totalUnread)` (`useFaviconBadge`'s effect: on mount, then
    /// whenever the total changes).
    pub fn set_badge_count(&self, n: u32) {
        let mut inner = self.inner();
        if inner.badge == Some(n) {
            return;
        }
        inner.badge = Some(n);
        drop(inner);
        self.desktop.set_badge(&dock_label(n));
    }

    /// The count the dock shows.
    pub fn badge_count(&self) -> Option<u32> {
        self.inner().badge
    }

    /// A toast outside the workspaces' rows: the community's (U16c), which
    /// the renderer shows itself (`new Notification(...)`): no prefs, no
    /// focus gate, nothing stashed for a jump.
    pub fn post(&self, toast: &Toast) {
        self.desktop.post(toast);
    }
}

/// `row.sessionId` when truthy.
fn session_of(row: &NotificationRow) -> Option<&str> {
    row.session_id.as_deref().filter(|s| !s.is_empty())
}

impl OsNotifier for OsDelivery {
    /// `notify(row)` with the bridge.
    fn notify(&self, row: &NotificationRow, gate: DeliverGate) {
        let mut inner = self.inner();
        let deliver = should_deliver_os_notification(DeliverInputs {
            enabled: inner.prefs.enabled,
            // The renderer's flag; the bridge ignores it (macOS decides).
            state: NotifyState::Granted,
            has_bridge: true,
            attending: gate.attending,
            is_same_session: gate.is_same_session,
            is_actionable_kind: gate.is_actionable_kind,
        });
        if !deliver {
            return;
        }
        let session = session_of(row);
        if let Some(s) = session {
            inner.last_notified.insert(s.to_owned(), row.clone());
        }
        drop(inner);
        self.desktop.post(&Toast {
            tag: tag(session, &row.id),
            title: row.title.clone(),
            // `row.body ?? ""`.
            body: row.body.clone().unwrap_or_default(),
            silent: false,
        });
    }

    /// `sendTestNotification()` with the bridge: shown, whatever the prefs
    /// and the focus; no session, so its click only raises the window.
    fn test(&self, title: &str, body: &str) -> bool {
        let n = {
            let mut inner = self.inner();
            inner.tests += 1;
            inner.tests
        };
        self.desktop.post(&Toast {
            tag: tag(None, &format!("test-{}-{n}", self.run)),
            title: title.to_owned(),
            body: body.to_owned(),
            silent: false,
        });
        true
    }
}
