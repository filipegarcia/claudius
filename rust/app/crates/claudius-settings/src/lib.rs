//! The Settings page (U13), slice 1: the settings the React page reads from
//! `GET /api/settings?scope=<scope>&cwd=<cwd>` (`app/api/settings/route.ts`,
//! served by the engine's `claudius-server` settings routes), as a model over
//! the [`SettingsData`] trait. The page's view and the editing come in later
//! slices; this crate is the data they read.

pub mod data;
pub mod fixture;

pub use data::{Scope, SettingsData, SettingsFuture, TransportSettingsData};
