//! The native app's self-updater in the UI (U19f), over
//! claudius-self-update (U19b-U19e):
//!
//! - [`Updater`] ([`updater`]): `useElectronUpdater` joined to
//!   electron/ipc/updater.ts's handlers: the status, one check on the first
//!   window, check / download / apply / the App Management link, and the
//!   quit once the swap starts;
//! - [`UpdaterOps`] ([`ops`]): the work outside the UI, the app's
//!   [`NativeOps`] (armed only from a `.app` bundle and never with
//!   `CLAUDIUS_UPDATER_DISABLED=1`: [`arming`]) or the tests' [`fixture`];
//! - [`UpdaterCard`] ([`view`]): the Settings page's desktop "Self-update"
//!   card (`ElectronUpdaterSettings`), drawn from [`card`]'s model.
//!
//! The banner and the update modal (`UpdaterBanner.tsx`, `UpdateModal.tsx`)
//! are U30's; they will read the same [`Updater`].

pub mod arming;
pub mod card;
pub mod fixture;
pub mod ops;
pub mod updater;
pub mod view;

pub use card::Action;
pub use ops::{NativeOps, OpFuture, StatusSender, UpdaterOps};
pub use updater::{Updater, UpdaterEvent};
pub use view::{CardEvent, UpdaterCard};
