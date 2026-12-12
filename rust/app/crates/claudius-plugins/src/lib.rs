//! The Plugins page (U13p): `app/plugins/page.tsx` with
//! `lib/client/usePlugins.ts`, 1:1 for its core. The header (the count,
//! "loading…", the read error, the live-status error, Refresh and Reload),
//! the scope tabs with their "on" counts and the active scope's settings
//! path, the banner for a settings file that doesn't load, the "Install a
//! plugin" form (`/plugin install <ref>` to the workspace's live session,
//! the ref lint and the engine's trust warning), the catalog of cached
//! marketplaces (search, category chips, Install), the plugin load errors
//! (with the managed-settings lock), and the installed list with each
//! row's "enabled here" toggle, badges, version-list note and details.
//! An open row of a plugin with `userConfig` shows its options form
//! (U13p1). The Marketplaces section (U13p2) closes the page: the active
//! scope's extra, allowed and blocked sources, each row's Remove, and the
//! add form (name, github / url, source) with its two lints and the
//! engine's add-marketplace note.
//!
//! - [`types`]: the JSON as the page reads it, the labels and the rules.
//! - [`options`]: the options form's rules (`plugin-config.ts`).
//! - [`marketplaces`]: the Marketplaces section's rules
//!   (`lintMarketplaceRef`, the redacted source views, the add form).
//! - [`page`]: the page as a model ([`page::PluginsPage`]).
//! - [`data`]: the requests ([`PluginsData`], [`TransportPluginsData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::PluginsScreen`]).

pub mod data;
pub mod fixture;
pub mod marketplaces;
pub mod options;
pub mod page;
pub mod types;
pub mod view;

pub use data::{PluginsData, TransportPluginsData};
pub use view::{PluginsEvent, PluginsScreen};
