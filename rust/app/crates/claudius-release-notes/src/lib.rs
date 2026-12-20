//! The native Release notes page (U14e): `app/release-notes/page.tsx` with
//! `lib/shared/release-notes.ts`, the `useReleaseNotes` hook
//! (`lib/client/whats-new.ts`) and the components it mounts
//! (`ReleaseNoteSection`, `ChangelogGroups`).
//!
//! The rules are pure ([`notes`]: the file's parse and the version
//! compare; [`page::ReleasesPage`]: the list's state and labels);
//! [`data::ReleaseNotesData`] is the page's one fetch (live over a
//! `claudius_transport::Transport`, or [`fixture::FixtureReleaseNotesData`]);
//! [`view::ReleaseNotesScreen`] is the GPUI screen.

pub mod data;
pub mod fixture;
pub mod notes;
pub mod page;
pub mod view;
pub mod whats_new;
pub mod whats_new_view;

pub use data::{ReleaseNotesData, TransportReleaseNotesData};
pub use view::{ReleaseNotesEvent, ReleaseNotesScreen};
pub use whats_new::{
    LAST_SEEN_KEY, PREVIOUS_SEEN_KEY, RECENT_LIMIT, WhatsNewState, WhatsNewStatus,
};
pub use whats_new_view::{WhatsNewEvent, WhatsNewView};
