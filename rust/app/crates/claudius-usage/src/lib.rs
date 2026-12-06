//! The native Account page (U14b): `app/usage/page.tsx` (the account
//! switcher and its Add form with the browser sign-in, the Account section,
//! the provider cards, the logout and counters notes) and the
//! `SpendOverview` it mounts (`components/cost/SpendOverview.tsx` with
//! `useCostOverview`).
//!
//! The rules are pure ([`page::UsagePage`], [`overview`] and the formats in
//! [`format`], each citing its TS); [`data::UsageData`] is the page's
//! fetches (live over a `claudius_transport::Transport`, or
//! [`fixture::FixtureUsageData`]); [`view::UsageScreen`] is the GPUI screen.

pub mod data;
pub mod fixture;
pub mod format;
pub mod overview;
pub mod page;
pub mod types;
pub mod view;

pub use data::{TransportUsageData, UsageData};
pub use view::{UsageEvent, UsageScreen};
