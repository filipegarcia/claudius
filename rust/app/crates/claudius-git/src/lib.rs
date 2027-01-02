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
//!
//! U12g: the three drag handles ([`resize`]) and the busy indicators that
//! spin or pulse ([`motion`]). U12i: the console's output and the read-only
//! diff's lines are selectable text, and the editor's Tab types two spaces.
//! U36c2q / U36c2aa: the read-only diff's lines and the Git console's output
//! set their tabs at Chromium's stops (with wrapping and `break-words` in the
//! console), still selectable ([`selectable_tab_text`]).

pub mod branches;
pub mod changes;
mod changes_rows;
pub mod commit_box;
pub mod commit_prefix;
pub mod console;
pub mod data;
pub mod diff;
pub mod editor;
pub mod fixture;
pub mod menu;
pub mod motion;
pub mod page;
pub mod poll;
pub mod pr_badge;
pub mod resize;
pub use claudius_gpui_theme::selectable as selectable_tab_text;
pub mod types;
pub mod view;
