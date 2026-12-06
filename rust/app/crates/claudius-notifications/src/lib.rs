//! The native in-app notifications center (U15a):
//! `components/notifications/NotificationsProvider.tsx` (the per-workspace
//! unread state, its live stream and the read actions),
//! `lib/client/useNotificationCenter.ts` and
//! `components/nav/NotificationsDrawer.tsx` (the rail's inbox).
//!
//! The rules are pure: [`state`] is the provider's `byWorkspace` map, its
//! `recent` buffer and the on-arrival auto-read gate; [`center`] is the
//! drawer's list and how each row reads; [`os`] is the seam U15b delivers
//! OS notifications through (`shouldDeliverOsNotification`).
//! [`data::NotificationsData`] is the requests and the stream (live over a
//! `claudius_transport::Transport`, or [`fixture::FixtureNotificationsData`]);
//! [`view::NotificationCenter`] is the GPUI entity: the provider's state,
//! which the shell's badges read, and the drawer it draws.

pub mod center;
pub mod data;
pub mod fixture;
pub mod os;
pub mod state;
pub mod types;
pub mod view;

pub use data::{NotificationsData, StreamMsg, TransportNotificationsData};
pub use os::{DeliverGate, NoOsNotifier, OsNotifier};
pub use view::{CenterEvent, Host, NotificationCenter};
