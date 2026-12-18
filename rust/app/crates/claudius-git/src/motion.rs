//! The page's busy indicators (U12g): when each one moves. Tailwind's
//! `animate-spin` (`spin 1s linear infinite`, one turn a second) turns the
//! refresh arrows and the `Loader2`s; `animate-pulse` fades Generate's
//! sparkles. The view draws them as the other pages do: a private
//! `spinning_icon` over GPUI's `with_animation`, and the shared
//! [`claudius_gpui_theme::motion::pulse`]. Both ask for frames only while
//! they are drawn, and `App::reduce_motion` holds them still, as
//! `globals.css`'s reduced-motion rule stills the CSS ones.

use std::time::Duration;

use crate::page::GitPage;

/// `animate-spin`'s turn.
pub const SPIN: Duration = Duration::from_secs(1);

/// Which indicators move, from the page's busy flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spinners {
    /// The header's Refresh (page.tsx:1782), the changes list's
    /// (ChangesList.tsx:491, `refreshing={statusLoading}`) and the file
    /// window's and `/git/file` page's (GitFileWindow.tsx:69): `RefreshCw`
    /// while `statusLoading` (the window's `useGitStatus` `loading`).
    pub status: bool,
    /// The branch popover's Refresh (BranchSwitcher.tsx:487): while the
    /// branch list loads.
    pub branches: bool,
    /// Generate's `Sparkles` pulse (CommitBox.tsx:427): while generating.
    pub generating: bool,
    /// Commit & Push's `Loader2` (CommitBox.tsx:492-493): while cancelling.
    pub cancelling: bool,
    /// The editor's Save `Loader2` (FileEditor.tsx:754-755): while saving.
    pub saving: bool,
    /// The Split old side's header `Loader2` (FileEditor.tsx:793-794):
    /// while the old text loads.
    pub old_side: bool,
    /// The console prompt's submit `Loader2` (GitConsole.tsx:448-449):
    /// while a typed command runs.
    pub prompt: bool,
}

/// When each indicator moves.
pub fn spinners(p: &GitPage) -> Spinners {
    let editor = p.editor.as_ref();
    Spinners {
        status: p.status_loading,
        branches: p.branches.loading,
        generating: p.commit_box.generating,
        cancelling: p.commit_box.cancelling,
        saving: editor.is_some_and(|e| e.saving),
        old_side: editor.is_some_and(|e| e.old_loading),
        prompt: p.console.prompt.running,
    }
}
