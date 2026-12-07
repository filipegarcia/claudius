//! The Community page (U16a): `app/community/page.tsx`, 1:1. The opt-in
//! (`useCommunityConsent`: the consent prompt, the opted-out screen), then
//! `CommunityChat`: the rooms, one event stream per open room
//! (`useCommunity`), the message list with its load-older button and
//! per-room cache, the composer, the nickname picker, the pinned banner,
//! the kill-switch banner and the admin's members list; and the direct
//! messages (U16b: `use-dms.ts`, `DMThread`, `NewDMModal`); the community
//! notifications (U16c: `use-community-notifications.ts`, the app-wide
//! provider); and the AdminPanel (U16d: `AdminPanel.tsx` over the hook's
//! admin calls).
//!
//! - [`types`]: the wire types and the pure helpers.
//! - [`page`]: the page as a model ([`page::CommunityPage`]).
//! - [`dms`]: the direct messages, part of that model.
//! - [`admin`]: the AdminPanel, part of that model.
//! - [`notify`]: the community notifications as a model (the unread
//!   counts, the watermarks, the fanout, the toasts), and [`notifier`]:
//!   the app-wide owner that runs it ([`notifier::CommunityNotifier`]).
//! - [`data`]: the requests ([`CommunityData`], [`TransportCommunityData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::CommunityScreen`]).

pub mod admin;
pub mod data;
pub mod dms;
pub mod fixture;
pub mod notifier;
pub mod notify;
pub mod page;
pub mod types;
pub mod view;

pub use data::{CommunityData, TransportCommunityData};
pub use notifier::{CommunityNotifier, NotifierEvent};
pub use view::{Badges, CommunityEvent, CommunityScreen};
