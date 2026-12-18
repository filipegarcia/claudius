//! The Hooks page (U13e): `app/[workspaceId]/hooks/page.tsx`, 1:1. The
//! Claude Code hooks of one settings scope at a time (user, project or
//! local; the header's Workspace / Account toggle picks which ones the
//! scope bar offers), every hook event by category with its matcher groups
//! and handlers, a search over the events, the scope's `disableAllHooks`
//! switch, an add form (event, matcher, handler type and its fields) and a
//! remove after a confirm. Stale shapes the engine won't run are flagged:
//! a legacy `{agent}` hook, an agent hook on PermissionRequest, an
//! `onFailure: "block"` the engine ignores.
//!
//! - [`types`]: the JSON as the page reads it, the event table, the
//!   `onFailure` rules and a handler's line.
//! - [`form`]: the add form, its checks and the group it posts.
//! - [`page`]: the page as a model ([`page::HooksPage`]).
//! - [`data`]: the requests ([`HooksData`], [`TransportHooksData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::HooksScreen`]).

pub mod data;
pub mod fixture;
pub mod form;
pub mod page;
pub mod types;
pub mod view;

pub use data::{HooksData, TransportHooksData};
pub use view::{HooksEvent, HooksScreen, RouteInfo};
