//! The Settings page (U13, U29): the settings the React page reads from
//! `GET /api/settings/full?cwd=<cwd>` (`app/api/settings/full/route.ts`,
//! served by the engine's `claudius-server` settings routes), as a model over
//! the [`SettingsData`] trait, and the page's pure rules: the SDK settings
//! catalog ([`catalog`]), the search box ([`search`]), saves that send what
//! changed ([`save`]), the header's Refresh, mode toggle and Save
//! ([`header`]), the "Other" section's rows and add-key row ([`other`]),
//! the import's progress ([`import`]) and the advisor and auto-compact
//! fields ([`advisor`], [`auto_compact`]). The view is
//! `claudius-app`'s `settings` module.

pub mod advisor;
pub mod auto_compact;
pub mod auto_memory;
pub mod catalog;
pub mod chat;
pub mod data;
pub mod fixture;
pub mod header;
pub mod import;
pub mod model_picker;
pub mod other;
pub mod override_note;
pub mod save;
pub mod search;

pub use data::{
    SaveFailure, SaveFuture, Scope, ScopedSettings, SettingsData, SettingsFuture,
    TransportSettingsData,
};
