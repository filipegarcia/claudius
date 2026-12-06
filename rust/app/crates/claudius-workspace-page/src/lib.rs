//! The Workspace settings page (U25), 1:1 with
//! `app/[workspaceId]/workspace/page.tsx`: the "Search settings" filter,
//! Identity (the name, the root with the directory picker, the icon, Delete
//! workspace), the move-sessions prompt when the root changes, Defaults for
//! new chats, the commit message prefix, Notifications, and Save with its
//! states.
//!
//! - [`page`]: the pure model, each rule citing its TS line.
//! - [`data`]: the requests ([`data::WorkspacePageData`]: U24's
//!   `WorkspacesData` plus the move and the mark-read calls), over the
//!   transport or the in-memory [`fixture`].
//! - [`view`]: [`WorkspaceScreen`], the page on screen.
//!
//! U24's `claudius-workspaces-ui` supplies the directory picker, the icon
//! section, the move-sessions prompt and its rules.

pub mod data;
pub mod fixture;
pub mod page;
pub mod view;

pub use data::{TransportWorkspacePageData, WorkspacePageData};
pub use view::{PageEvent, RouteInfo, WorkspaceScreen};
