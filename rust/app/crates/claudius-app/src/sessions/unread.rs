//! The unread notification counts the Sessions page badges its rows with
//! (U15a1): the notifications center's one map, read as the page reads
//! `NotificationsProvider`'s context,
//! `unreadBySessionByWorkspace[workspaceId] ?? {}`
//! (`app/[workspaceId]/sessions/page.tsx:58-67`), keyed by the page's own
//! workspace (the URL's), not the active one.
//!
//! The page opens no stream and keeps no counts of its own. The center
//! (`claudius-notifications`, made by the shell's `notifications::sync`)
//! owns the one `GET /api/notifications/stream`, the `/counts` fetches and
//! the version-gated `byWorkspace` map (NotificationsProvider.tsx:111-139,
//! :223-364); the shell hands it to the Sessions screen when it makes it,
//! and the screen observes it: each change of the center re-reads the
//! page's workspace's per-session counts, as a provider update re-renders
//! the page (:394-398 → page.tsx:64-67). A read from anywhere (the drawer's
//! "Mark read" or "Mark all read", a tab's `markSessionRead`, the tile
//! menu's "Clear N notifications") reaches the page as the server's next
//! `state` event on that one stream, with no request of the page's own.
//!
//! Without a center (a shell with no notifications data) the counts are
//! empty: `useNotificationsContext()` outside the provider is its `EMPTY`
//! value (NotificationsProvider.tsx:593-620).

use std::collections::BTreeMap;

use claudius_notifications::NotificationCenter;
use gpui_kit::{App, Entity, Subscription};

/// The center the page reads, while the shell has one, with the screen's
/// observation of it (dropped with it).
#[derive(Default)]
pub(crate) struct CenterLink {
    center: Option<Entity<NotificationCenter>>,
    _observe: Option<Subscription>,
}

impl CenterLink {
    /// Reads `center`; `observe` is the screen's observation of it.
    pub(crate) fn new(center: Entity<NotificationCenter>, observe: Subscription) -> Self {
        CenterLink {
            center: Some(center),
            _observe: Some(observe),
        }
    }

    /// `unreadBySessionByWorkspace[workspaceId] ?? {}`: the per-session
    /// counts of `workspace_id` in the center's map, empty without a
    /// center.
    pub(crate) fn per_session(&self, workspace_id: &str, cx: &App) -> BTreeMap<String, u32> {
        self.center
            .as_ref()
            .map(|c| c.read(cx).unread().per_session(workspace_id))
            .unwrap_or_default()
    }
}
