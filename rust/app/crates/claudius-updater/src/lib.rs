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
//! - [`UpdaterBanner`] ([`banner_view`], U30): the strip under the title
//!   bar (`UpdaterBanner.tsx`'s packaged-app branch), drawn from
//!   [`banner`]'s model over the same [`Updater`], and the floating
//!   [`UpdateModal`] ([`modal_view`], `UpdateModal.tsx`) it opens, drawn
//!   from [`modal`]'s, with its "What's new" list ([`changelog`]).
//!
//! The git-checkout halves of `UpdaterBanner` (`WebUpdaterBanner`, the
//! `/updater` page's modes, Resolve with Claude) aren't ported: the native
//! app is never a checkout (U30).

pub mod arming;
pub mod banner;
pub mod banner_view;
pub mod card;
pub mod changelog;
mod draw;
pub mod fixture;
pub mod modal;
pub mod modal_view;
pub mod ops;
pub mod updater;
pub mod view;

pub use banner::UPDATE_DISMISS_KEY;
pub use banner_view::{BannerEvent, UpdaterBanner};
pub use card::Action;
pub use changelog::{ChangelogData, TransportChangelogData};
pub use modal_view::UpdateModal;
pub use ops::{NativeOps, OpFuture, StatusSender, UpdaterOps};
pub use updater::{Updater, UpdaterEvent};
pub use view::{CardEvent, UpdaterCard};
