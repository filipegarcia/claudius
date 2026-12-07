//! Workspace management (U24), 1:1 with the React components:
//! `components/workspaces/{WorkspaceForm,DirectoryPicker,
//! WorkspaceContextMenu,MoveSessionsPrompt}.tsx`, their call sites in
//! `components/nav/WorkspaceSwitcher.tsx`, and
//! `components/welcome/WelcomeSplash.tsx` (its create path and its sign-in).
//!
//! Pure models first, each rule citing its TS line:
//! - [`types`]: the JSON the dialogs read, the icon palette,
//!   `letterFallback`, the listing and its TCC sentinel, the breadcrumbs.
//! - [`form`]: the new / edit form, with the reusable [`form::IconPicker`].
//! - [`picker`]: the directory picker (reused by U25).
//! - [`menu`]: the rail's context menu and the drag reorder.
//! - [`move_sessions`]: the move-sessions prompt's rules (for U25).
//! - [`welcome`]: the first-run page's steps and its sign-in in place.
//!
//! Then the requests ([`data::WorkspacesData`], over the transport or the
//! in-memory [`fixture`]) and the views ([`view`]).

pub mod data;
pub mod fixture;
pub mod form;
pub mod menu;
pub mod move_sessions;
pub mod picker;
pub mod types;
pub mod view;
pub mod welcome;

pub use data::{TransportWorkspacesData, WorkspacesData};
pub use view::form::{FormEvent, WorkspaceForm};
pub use view::menu::{MenuEvent, WorkspaceMenu};
pub use view::picker::{DirectoryPicker, PickerEvent};
pub use view::welcome::{WelcomeEvent, WelcomeScreen};
