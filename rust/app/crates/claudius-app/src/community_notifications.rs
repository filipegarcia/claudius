//! The community notifications (U16c) in the shell: claudius-community's
//! [`CommunityNotifier`] (`CommunityNotificationsProvider`, mounted at the
//! layout root), once [`Shell::set_community_notifications_data`] gave it
//! data. It lives as long as the shell, whatever the route:
//!
//! - it is made on the first frame, over the shell's `localStorage`, and
//!   told each frame what the page knows: the consent in the store, and
//!   while `CommunityChat` is mounted its nick and the room and DM peer in
//!   view (none while the window is hidden, `document.hidden`). The window
//!   hidden or shown is told at once, without a frame: macOS draws no
//!   frame for a hidden window (it stops its display link), where the
//!   TS's `visibilitychange` listeners run anyway (CommunityChat.tsx:81-115,
//!   U16c1);
//! - its counts go to the Community page (the rooms' and the DM rows'
//!   badges, the header's bell) and to the rail's Community tile
//!   (`community-notification-badge`, "Community (N unread)");
//! - its writes go to the store, its cache writes to the page's shared
//!   message cache, its toasts to the OS through U15b's [`OsDelivery`]
//!   (as the renderer's `new Notification(...)`: no workspace prefs, no
//!   focus gate), whose click raises the window and opens `/community`.
//!
//! The dock badge stays the workspaces' (`useFaviconBadge(totalUnread)`
//! doesn't count the community).

use std::sync::Arc;

use claudius_community::notifier::{ChatInView, NotifierHost};
use claudius_community::notify::{NotifyLocal, NotifyToast};
use claudius_community::page::LS_CONSENT;
use claudius_community::types::Consent;
use claudius_community::{CommunityData, CommunityNotifier, NotifierEvent};
use claudius_os_notifications::Toast;
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, Subscription};

use crate::shell::Shell;

/// The shell's community notifications: their data, then the notifier.
#[derive(Default)]
pub(crate) struct CommunityNotificationsSlot {
    data: Option<Arc<dyn CommunityData>>,
    notifier: Option<(Entity<CommunityNotifier>, Vec<Subscription>)>,
    /// `Shell::window_hidden` as last told the notifier.
    told_hidden: bool,
}

impl Shell {
    /// Starts the community notifications over `data` (made on the next
    /// render), as the layout mounts the provider on every page.
    pub fn set_community_notifications_data(
        &mut self,
        data: Arc<dyn CommunityData>,
        cx: &mut Context<Self>,
    ) {
        self.community_notifications = CommunityNotificationsSlot {
            data: Some(data),
            ..Default::default()
        };
        cx.notify();
    }

    /// The notifier, once made.
    pub fn community_notifier(&self) -> Option<Entity<CommunityNotifier>> {
        self.community_notifications
            .notifier
            .as_ref()
            .map(|(n, _)| n.clone())
    }
}

/// The header's bell: `setEnabled(!enabled)` (nothing without a notifier,
/// as the provider's `EMPTY`).
pub(crate) fn toggle(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(n) = shell.community_notifier() {
        n.update(cx, |n, cx| n.toggle(cx));
    }
}

/// A notifier event, carried out.
fn on_event(shell: &mut Shell, ev: &NotifierEvent, cx: &mut Context<Shell>) {
    match ev {
        NotifierEvent::Store { key, value } => match value {
            Some(v) => shell.store.set(key, v),
            None => shell.store.remove(key),
        },
        NotifierEvent::Cache(op) => match shell.community_screen() {
            Some(screen) => screen.update(cx, |s, cx| s.apply_cache(op, cx)),
            // No page yet: straight into the store.
            None => {
                let key = claudius_community::page::LS_MESSAGES;
                let mut cache = shell
                    .store
                    .get(key)
                    .map(claudius_community::page::read_cache)
                    .unwrap_or_default();
                if op.apply(&mut cache) {
                    let json = claudius_community::page::write_cache(&cache);
                    shell.store.set(key, &json);
                }
            }
        },
        NotifierEvent::Toast(t) => {
            if let Some(delivery) = shell.os_delivery() {
                delivery.post(&toast(t));
            }
        }
    }
}

/// The OS toast for one of the hook's (the default sound, as a web
/// `Notification` without `silent`).
pub(crate) fn toast(t: &NotifyToast) -> Toast {
    Toast {
        tag: t.tag.clone(),
        title: t.title.clone(),
        body: t.body.clone(),
        silent: false,
    }
}

/// Makes the notifier if it's due, tells it the page, and hands its
/// counts to the Community page.
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.community_notifications.data.clone() else {
        return;
    };
    let notifier = match &shell.community_notifications.notifier {
        Some((n, _)) => n.clone(),
        None => {
            let local = NotifyLocal::read(|k| shell.store.get(k).map(str::to_owned));
            let notifier = cx.new(|cx| CommunityNotifier::new(data, local, cx));
            let shell_entity = cx.entity();
            let subs = vec![
                cx.observe(&notifier, |_, _, cx| cx.notify()),
                cx.subscribe(&notifier, |this: &mut Shell, _, ev: &NotifierEvent, cx| {
                    on_event(this, ev, cx)
                }),
                // The window hidden or shown (`Shell::set_window_hidden`
                // notifies): told now, not on the next frame, which a
                // hidden window doesn't get (the module docs). Weak both
                // ways, unlike `observe_self`.
                cx.observe(&shell_entity, |this: &mut Shell, _, cx| {
                    if this.community_notifications.told_hidden != this.window_hidden {
                        sync(this, cx);
                    }
                }),
            ];
            shell.community_notifications.notifier = Some((notifier.clone(), subs));
            notifier
        }
    };
    let consent = Consent::parse(shell.store.get(LS_CONSENT));
    let visible = !shell.window_hidden;
    shell.community_notifications.told_hidden = shell.window_hidden;
    let screen = shell.community_screen();
    let chat = screen.as_ref().and_then(|s| {
        let page = s.read(cx).page()?;
        let chat = page.chat.as_ref()?;
        Some(ChatInView {
            nick: page.local.nick.clone(),
            room: visible.then(|| chat.current_room.clone()),
            peer: chat.dms.current_peer.clone().filter(|_| visible),
        })
    });
    notifier.update(cx, |n, cx| n.set_host(NotifierHost { consent, chat }, cx));
    if let Some(screen) = screen {
        let badges = notifier.read(cx).badges();
        screen.update(cx, |s, cx| s.set_badges(badges, cx));
    }
}

/// `community.unreadCount` (0 without a notifier).
pub(crate) fn unread_count(shell: &Shell, cx: &gpui_kit::App) -> u32 {
    shell
        .community_notifier()
        .map_or(0, |n| n.read(cx).unread_count())
}

/// The Community tile's label (WorkspaceSwitcher.tsx:554): "Community (N
/// unread)" while the bell is on and something is unread.
pub(crate) fn tile_label(shell: &Shell, cx: &gpui_kit::App) -> String {
    let n = unread_count(shell, cx);
    let enabled = shell
        .community_notifier()
        .is_some_and(|c| c.read(cx).enabled());
    if enabled && n > 0 {
        format!("Community ({n} unread)")
    } else {
        "Community".into()
    }
}

/// The Community tile's badge (`community-notification-badge`): the
/// workspace tiles' corner badge, whenever something is unread.
pub(crate) fn tile_badge(
    shell: &Shell,
    c: &crate::ui::Colors,
    cx: &gpui_kit::App,
) -> Option<AnyElement> {
    let n = unread_count(shell, cx);
    (n > 0).then(|| {
        crate::notifications::corner_badge(
            n,
            "community-notification-badge".into(),
            c.accent,
            c.background,
        )
    })
}
