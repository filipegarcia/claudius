//! The seam U15b delivers OS notifications through (out of scope here: the
//! OS toast and the dock badge).
//!
//! The center hands [`OsNotifier::notify`] every live row the on-arrival
//! gate didn't read (the provider's `notifyRef.current(row)`), with the
//! inputs of `shouldDeliverOsNotification` it knows ([`DeliverGate`]);
//! [`OsNotifier::test`] is the status line's "Send test notification"
//! (`sendTestNotification`: the desktop bridge's `notifications.show`,
//! bypassing the workspace pref and the foreground gate).
//!
//! `shouldDeliverOsNotification`'s inputs and where U15b reads them:
//! - `enabled`: the active workspace's `defaults.notifications.enabled`
//!   (`useNotifications`' `enabled`, `!== false`);
//! - `state`: the OS authorisation (the desktop's; the renderer flag is
//!   ignored with a bridge);
//! - `hasBridge`: true natively (the app is the bridge);
//! - `attending`, `isSameSession`, `isActionableKind`: [`DeliverGate`].
//!
//! [`should_deliver_os_notification`] is the pure gate, ported with its
//! tests; [`NoOsNotifier`] delivers nothing until U15b.

use crate::types::NotificationRow;

/// `NotifyState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyState {
    Default,
    Granted,
    Denied,
    Unsupported,
}

/// `shouldDeliverOsNotification`'s options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeliverInputs {
    pub enabled: bool,
    pub state: NotifyState,
    pub has_bridge: bool,
    pub attending: bool,
    pub is_same_session: bool,
    pub is_actionable_kind: bool,
}

/// `shouldDeliverOsNotification(opts)` (lib/client/useNotifications.ts).
pub fn should_deliver_os_notification(o: DeliverInputs) -> bool {
    if !o.enabled {
        return false;
    }
    if !o.has_bridge && o.state != NotifyState::Granted {
        return false;
    }
    if o.attending && o.is_same_session && !o.is_actionable_kind {
        return false;
    }
    true
}

/// What the center knows of a row's delivery when it arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeliverGate {
    /// The window is shown and focused.
    pub attending: bool,
    /// The row is for the session on screen.
    pub is_same_session: bool,
    pub is_actionable_kind: bool,
}

/// Where OS notifications go (U15b).
pub trait OsNotifier: Send + Sync + 'static {
    /// A live row the gate didn't read on arrival.
    fn notify(&self, row: &NotificationRow, gate: DeliverGate);
    /// "Send test notification": whether one was dispatched.
    fn test(&self, title: &str, body: &str) -> bool;
}

/// No OS delivery (until U15b).
pub struct NoOsNotifier;

impl OsNotifier for NoOsNotifier {
    fn notify(&self, _row: &NotificationRow, _gate: DeliverGate) {}

    /// The status line's menu shows "Sent" (the desktop bridge's answer).
    fn test(&self, _title: &str, _body: &str) -> bool {
        true
    }
}
