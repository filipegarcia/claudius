//! The Permissions page (U13g): `app/[workspaceId]/permissions/page.tsx`,
//! 1:1. The allow / ask / deny rules of one settings file at a time (the
//! header's Workspace / Account toggle: the project and local files, or
//! the user's), added and removed one rule at a time (CC 2.1.323's
//! `ruleDelta`); the working-directory toggles and "Deny instead of
//! prompting"; the rule lints as warnings; a failed save's banner (CC
//! 2.1.326); the account side's Auto mode tab (the classifier's lists, the
//! classify-all-shell toggle, Reset to defaults); and the workspace
//! session's recent denials.
//!
//! - [`lint`]: the rule lints (`lib/shared/permission-rule-lint.ts`).
//! - [`types`]: the JSON as the page reads it, its labels and rules.
//! - [`page`]: the page as a model ([`page::PermissionsPage`]).
//! - [`data`]: the requests ([`PermissionsData`],
//!   [`TransportPermissionsData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::PermissionsScreen`]).

pub mod data;
pub mod fixture;
pub mod lint;
pub mod page;
pub mod types;
pub mod view;

pub use data::{PermissionsData, TransportPermissionsData};
pub use view::{PermissionsEvent, PermissionsScreen, RouteInfo};
