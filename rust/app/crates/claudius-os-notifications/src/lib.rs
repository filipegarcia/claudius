//! OS notifications and the dock badge (U15b), filling U15a's
//! [`OsNotifier`](claudius_notifications::OsNotifier) seam as the desktop
//! app does:
//!
//! - `electron/ipc/notifications.ts`: a toast per row (title, body, the
//!   default sound) and its click (raise the window, then jump);
//! - `shouldDeliverOsNotification` and `notify` in
//!   `lib/client/useNotifications.ts`: the workspace's `enabled` and
//!   `onClick` prefs, the focus gate, the rows stashed by session;
//! - `electron/ipc/badge.ts` and `useFaviconBadge`: the dock's unread count.
//!
//! [`deliver::OsDelivery`] holds every rule over the [`deliver::Desktop`]
//! trait; [`macos::MacDesktop`] is the platform (`UNUserNotificationCenter`
//! and `NSDockTile`), [`fake::RecordingDesktop`] the tests'. [`platform`]
//! picks the one this OS has.

pub mod badge;
pub mod deliver;
pub mod fake;
#[cfg(target_os = "macos")]
pub mod macos;

use std::sync::Arc;

pub use deliver::{Click, Desktop, OsDelivery, Prefs, Toast};

/// No platform: nothing is shown (an OS without a port).
pub struct NoDesktop;

impl Desktop for NoDesktop {
    fn post(&self, _toast: &Toast) {}
    fn set_badge(&self, _label: &str) {}
}

/// This OS's platform.
pub fn platform() -> Arc<dyn Desktop> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::MacDesktop::new())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(NoDesktop)
    }
}
