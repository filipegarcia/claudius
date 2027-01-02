//! OS notifications and the dock badge (U15b) in the shell, through
//! claudius-os-notifications' [`OsDelivery`] once
//! [`Shell::set_os_delivery`] gave it one:
//!
//! - it is the notifications center's OS seam (U15a's
//!   [`Shell::set_os_notifier`]): every live row the center doesn't read on
//!   arrival, and the status line's "Send test notification";
//! - each frame it reads the active workspace's `defaults.notifications`
//!   (`enabled`, `onClick`), as the hook reads them on each render;
//! - the dock shows the total unread across every workspace
//!   (`useFaviconBadge(totalUnread)`): from the center's mount, then on each
//!   of its changes, through an observer, so the dock follows the stream
//!   while the window draws nothing (hidden or minimized);
//! - a toast's click (gpui's `on_system_notification_response`, which macOS
//!   calls on the main thread) raises the window and, when the workspace
//!   jumps on click, runs the center's `jumpTo` with the session's latest
//!   row: it is read, and the shell goes to it;
//! - the window's title carries the count, as `document.title` does in the
//!   desktop app ("(3) Claudius"; the Window menu, Mission Control).

use std::sync::Arc;

use claudius_notifications::NotificationCenter;
use claudius_notifications::state::badge_label;
use claudius_notifications::types::NotificationRow;
use claudius_os_notifications::{OsDelivery, Prefs};
use gpui_kit::{AnyWindowHandle, App, Context, Entity, EntityId, Window};

use crate::shell::Shell;

/// The shell's OS delivery: the delivery, the window a click raises, and
/// the center it observes.
#[derive(Default)]
pub(crate) struct OsNotificationsSlot {
    delivery: Option<Arc<OsDelivery>>,
    window: Option<AnyWindowHandle>,
    /// The center whose first count the badge has.
    counted: Option<EntityId>,
    /// The window title last set.
    title: Option<String>,
    /// A toast clicked under a question, its row to jump to: followed once
    /// that is answered, as a browser's page gets the click after its
    /// `confirm()` (GF201).
    clicked: Option<(String, Option<NotificationRow>)>,
}

/// The window's title for `n` unread (`useFaviconBadge`'s
/// `document.title`, `formatCount`: `99+` past 99).
pub(crate) fn window_title(n: u32) -> String {
    if n > 0 {
        format!("({}) {TITLE}", badge_label(n))
    } else {
        TITLE.into()
    }
}

/// `titleBase`: the window's own title (`open_main_window`).
const TITLE: &str = "Claudius";

impl Shell {
    /// OS notifications and the dock badge through `delivery`. Set it
    /// before the notifications center is made (the first frame after
    /// [`Shell::set_notifications_data`]), as main.rs does.
    pub fn set_os_delivery(&mut self, delivery: Arc<OsDelivery>, cx: &mut Context<Self>) {
        self.set_os_notifier(delivery.clone());
        self.os_notifications.delivery = Some(delivery);
        let shell = cx.entity().downgrade();
        cx.on_system_notification_response(move |response, cx| {
            if let Some(shell) = shell.upgrade() {
                shell.update(cx, |s, cx| s.os_notification_clicked(&response.tag, cx));
            }
        });
        cx.notify();
    }

    /// The window title the unread count last set (none before the
    /// center's first frame).
    pub fn unread_window_title(&self) -> Option<&str> {
        self.os_notifications.title.as_deref()
    }

    /// The OS delivery, once set.
    pub fn os_delivery(&self) -> Option<Arc<OsDelivery>> {
        self.os_notifications.delivery.clone()
    }

    /// A toast's click: the main process raises the window, then the
    /// renderer jumps to the session's latest row (`onJump` → `jumpTo`).
    pub fn os_notification_clicked(&mut self, tag: &str, cx: &mut Context<Self>) {
        let Some(delivery) = self.os_notifications.delivery.clone() else {
            return;
        };
        let click = delivery.clicked(tag);
        if click.raise {
            // `restore()` + `show()` + `focus()`; deferred, so it runs
            // outside whatever update the click arrived in.
            let window = self.os_notifications.window;
            cx.defer(move |cx| {
                cx.activate(true);
                if let Some(w) = window {
                    crate::main_window::show(w, cx);
                }
            });
        }
        if self.confirm_open(cx) {
            self.os_notifications.clicked = Some((tag.to_owned(), click.jump));
            return;
        }
        self.follow_click(tag, click.jump, cx);
    }

    fn follow_click(&mut self, tag: &str, jump: Option<NotificationRow>, cx: &mut Context<Self>) {
        if let Some(row) = jump
            && let Some(center) = self.notification_center()
        {
            center.update(cx, |c, cx| c.jump(&row, cx));
        }
        // A community toast (U16c): `window.location.href = "/community"`,
        // a new document (U21p6b4, U21p6b5).
        if claudius_community::notify::is_community_tag(tag) {
            self.document_load(cx);
            self.navigate(crate::route::Route::Community, cx);
        }
    }
}

/// The active workspace's prefs (`workspace?.defaults?.notifications`).
fn prefs(shell: &Shell) -> Prefs {
    Prefs::of_defaults(
        shell
            .state()
            .active_workspace()
            .and_then(|w| w.extra.get("defaults")),
    )
}

/// The dock count: every workspace's unread (`totalUnread`).
fn update(shell: &Shell, center: &Entity<NotificationCenter>, cx: &App) {
    if let Some(delivery) = &shell.os_notifications.delivery {
        delivery.set_badge_count(center.read(cx).unread().total_unread());
    }
}

/// The center changed: the prefs, the badge and the window title, without
/// waiting for a frame, which a covered window doesn't get (GF149).
pub(crate) fn center_changed(
    shell: &mut Shell,
    center: &Entity<NotificationCenter>,
    cx: &mut Context<Shell>,
) {
    if let Some(delivery) = &shell.os_notifications.delivery {
        delivery.set_prefs(prefs(shell));
        shell.os_notifications.counted = Some(center.entity_id());
    }
    update(shell, center, cx);
    let title = window_title(center.read(cx).unread().total_unread());
    if shell.os_notifications.title.as_deref() != Some(title.as_str()) {
        let (window, this) = (shell.main_window, cx.entity().downgrade());
        // Outside whatever update of the window this runs in.
        cx.defer(move |cx| {
            let set = window.update(cx, |_, window, _| window.set_window_title(&title));
            if set.is_ok() {
                this.update(cx, |s, _| s.os_notifications.title = Some(title))
                    .ok();
            }
        });
    }
}

/// Keeps the prefs and the window title current each frame, and gives the
/// badge the center's first count.
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let delivery = shell.os_notifications.delivery.clone();
    if let Some(delivery) = &delivery {
        shell.os_notifications.window = Some(window.window_handle());
        delivery.set_prefs(prefs(shell));
    }
    if shell.os_notifications.clicked.is_some() && !shell.confirm_open(cx) {
        let shell = cx.entity();
        cx.defer(move |cx| {
            shell.update(cx, |s, cx| {
                if let Some((tag, jump)) = s.os_notifications.clicked.take() {
                    s.follow_click(&tag, jump, cx);
                }
            })
        });
    }
    let Some(center) = shell.notification_center() else {
        return;
    };
    let title = window_title(center.read(cx).unread().total_unread());
    if shell.os_notifications.title.as_deref() != Some(title.as_str()) {
        window.set_window_title(&title);
        shell.os_notifications.title = Some(title);
    }
    if delivery.is_some() && shell.os_notifications.counted != Some(center.entity_id()) {
        shell.os_notifications.counted = Some(center.entity_id());
        update(shell, &center, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::window_title;

    #[test]
    fn the_window_title_carries_the_count() {
        assert_eq!(window_title(0), "Claudius");
        assert_eq!(window_title(1), "(1) Claudius");
        assert_eq!(window_title(99), "(99) Claudius");
        assert_eq!(window_title(100), "(99+) Claudius");
    }
}
