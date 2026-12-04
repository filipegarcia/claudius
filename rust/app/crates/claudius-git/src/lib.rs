//! The native Git page (U12a): `app/[workspaceId]/git/page.tsx` and the
//! components it mounts (`ChangesList`, `DiffViewer`, `CommitBox`,
//! `BranchSwitcher`, `useGitStatus`, `git-poll`) with the shared
//! `commit-prefix` and `pr-badge` helpers.
//!
//! The rules are pure ([`page::GitPage`] and the modules it drives, each
//! citing its TS line); [`data::GitData`] is the page's fetches (live over a
//! `claudius_transport::Transport`, or [`fixture::FixtureGitData`]); `view`
//! is the GPUI screen.
//!
//! U12b adds the rest of `components/git`: `FileEditor` ([`editor`], the
//! diff pane's editable file and its Unified / Split layout), `GitConsole`
//! ([`console`], the bottom panel and its `/shell` prompt),
//! `ChangeContextMenu` ([`menu`], a row's right click) and `GitFileView` /
//! `GitFileWindow` (the change in a second GPUI window,
//! [`view::GitScreen::file_window`]); U12f keeps the page's toggles in the
//! host's `localStorage` ([`view::Prefs`], [`view::GitEvent::Store`]).

pub mod branches;
pub mod changes;
pub mod commit_box;
pub mod commit_prefix;
pub mod console;
pub mod data;
pub mod diff;
pub mod editor;
pub mod fixture;
pub mod menu;
pub mod page;
pub mod poll;
pub mod pr_badge;
pub mod types;
pub mod view;
