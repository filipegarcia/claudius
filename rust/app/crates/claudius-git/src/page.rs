//! [`GitPage`]: `app/[workspaceId]/git/page.tsx` without GPUI. It holds the
//! page's state (the status and its poll, the checked set, the diff
//! selection and its diff, the busy op, the errors, the draft, the PR
//! badge, the console, the commit box and the branch popover) and runs its
//! handlers as the TS does, step by step: each step returns the [`Out`]s
//! the view carries out (a request, a timer, a question, a navigation), and
//! each answer comes back through [`GitPage::reply`].

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use indexmap::IndexSet;

use crate::branches::{AfterOp, BranchAction, BranchOp, BranchSwitcher};
use crate::changes::{self, DiffMode, DiffSelection, GroupKey, Grouped};
use crate::commit_box::{ComboStep, CommitBox};
use crate::commit_prefix::render_commit_prefix;
use crate::console::{Console, ConsoleStatus, mutates_git, shell_entry, summarize_git_error};
use crate::data::{DeleteTarget, MergeFailure, RemoteOp, StageOp, encode_uri_component};
use crate::diff::{DIFF_ROW_PAGE, ParsedDiff};
use crate::editor::{FileEditor, old_ref, shows_split};
use crate::menu::{self, MenuAction, MenuItem};
use crate::poll::{GIT_POLL_INTERVAL_MS, StatusPoll};
use crate::pr_badge::{self, BaseChip};
use crate::types::{
    BaseDivergence, BranchInfo, CommitOk, CommitPrefixConfig, DiffPayload, FilePayload,
    GitFileChange, GitStatusPayload, PrBadge, PrStatusPayload, ShellOut, js_number, js_slice_to,
    js_trim, plural,
};

/// `PR_STATUS_REPOLL_MS` (`app/[workspaceId]/git/page.tsx`, `943dad22`):
/// re-read the PR badge and base-divergence chips once a minute while visible.
pub const PR_STATUS_REPOLL_MS: f64 = 60_000.;

/// The workspace the page is for (`useWorkspaces`' active one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub commit_prefix: Option<CommitPrefixConfig>,
}

/// `busy`: the op in flight (its TS string is in `busy: <op>` errors).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Fetch,
    Pull,
    Push,
    Stage,
    Unstage,
    Discard,
    Commit,
    Checkout,
    Merge,
    Rebase,
    Rename,
    DeleteBranch,
}

impl Busy {
    pub fn as_str(self) -> &'static str {
        match self {
            Busy::Fetch => "fetch",
            Busy::Pull => "pull",
            Busy::Push => "push",
            Busy::Stage => "stage",
            Busy::Unstage => "unstage",
            Busy::Discard => "discard",
            Busy::Commit => "commit",
            Busy::Checkout => "checkout",
            Busy::Merge => "merge",
            Busy::Rebase => "rebase",
            Busy::Rename => "rename",
            Busy::DeleteBranch => "delete-branch",
        }
    }

    fn of_stage(op: StageOp) -> Busy {
        match op {
            StageOp::Stage => Busy::Stage,
            StageOp::Unstage => Busy::Unstage,
            _ => Busy::Discard,
        }
    }

    fn of_remote(op: RemoteOp) -> Busy {
        match op {
            RemoteOp::Fetch => Busy::Fetch,
            RemoteOp::Pull => Busy::Pull,
            RemoteOp::Push => Busy::Push,
        }
    }
}

/// One request, as [`crate::data::GitData`]'s methods take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Req {
    Status,
    Diff {
        path: String,
        mode: DiffMode,
    },
    Stage {
        paths: Vec<String>,
        op: StageOp,
    },
    Commit {
        message: String,
        stage_paths: Vec<String>,
    },
    CommitMessage {
        paths: Vec<String>,
    },
    GetDraft,
    SaveDraft {
        message: String,
    },
    ClearDraft,
    Branches,
    Checkout {
        name: String,
        create: bool,
        start_point: Option<String>,
    },
    Rename {
        old_name: String,
        new_name: String,
    },
    Delete {
        name: String,
        target: DeleteTarget,
    },
    Compare {
        base: String,
        head: String,
    },
    DiffWithWorktree {
        head: String,
    },
    Merge {
        name: String,
    },
    Rebase {
        onto: String,
        checkout_branch: Option<String>,
    },
    PullMerge,
    Remote {
        op: RemoteOp,
    },
    /// Push this branch, if it is still the current one (GF697).
    Push {
        branch: String,
    },
    /// Stop the commit that waits for its signing program (GF998).
    CancelSigning,
    PrStatus,
    ReadFile {
        path: String,
    },
    SaveFile {
        path: String,
        text: String,
    },
    Show {
        path: String,
        rev: String,
    },
    Shell {
        command: String,
    },
    Reveal {
        path: String,
    },
}

/// A request's answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The status, and how long it took (the poll's spacing).
    Status(Result<GitStatusPayload, String>, f64),
    Diff(Result<DiffPayload, String>),
    Done(Result<(), String>),
    Commit(Result<CommitOk, String>),
    Text(Result<String, String>),
    Output(Result<Option<String>, String>),
    Branches(Result<Vec<BranchInfo>, String>),
    Merge(Result<Option<String>, MergeFailure>),
    Pr(PrStatusPayload),
    File(Result<FilePayload, String>),
    Shell(Result<ShellOut, String>),
}

/// A file's editor with unsaved text, kept while its page isn't shown.
#[derive(Clone, Debug)]
pub struct Unsaved {
    sel: DiffSelection,
    editor: FileEditor,
}

impl Unsaved {
    pub fn path(&self) -> &str {
        &self.sel.path
    }
}

/// A TS `confirm(…)`: the question, and what a yes does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// Its number on this page: a dialog's answer names the question it
    /// drew ([`GitPage::answer_to`]).
    pub id: u64,
    pub message: String,
    pub then: Then,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    Discard(Vec<String>),
    Remote(RemoteOp),
    /// Push the branch the question named.
    Push(String),
    PullWithClaude,
    Remove {
        path: String,
        untracked: bool,
    },
    Rollback(String),
    /// The editor's unsaved text goes: for another selection, for another
    /// `?path=` of the file page, or with its window (GF369).
    Select(Option<DiffSelection>),
    ShowPath(String),
    CloseWindow,
    /// A new chat that resolves these.
    Resolve(Conflicts),
    DeleteLocal(String),
    ForceDelete {
        name: String,
        error: String,
    },
    DeleteRemote(String),
    Shelve(GitFileChange),
    /// `git <operation> --abort`.
    AbortOperation(&'static str),
}

/// What Claude is asked to resolve. The prompt is written on a yes, when the
/// list has been read again and says what kind each conflict is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflicts {
    pub from: ConflictOf,
    /// From the repository's top.
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictOf {
    Pull,
    /// The branch that was merged.
    Merge(String),
    /// `x onto y`.
    Rebase(String),
}

/// What the view does for the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Send `req`; hand its answer to [`GitPage::reply`] with `ticket`.
    Send(u64, Req),
    /// Fire [`GitPage::timer_fired`] with this id after `ms`.
    Arm { timer: u64, ms: f64 },
    /// Fire [`GitPage::pr_timer_fired`] with this id after `ms`.
    ArmPr { timer: u64, ms: f64 },
    /// `router.push(url)`.
    Navigate(String),
    /// Call [`GitPage::later`] with this after `ms`.
    After { ms: f64, then: Later },
    /// `navigator.clipboard.writeText`.
    Clipboard(String),
    /// The patch download (`<a download>`): save `text` as `file_name`,
    /// then [`GitPage::patch_saved`] with `done`.
    SavePatch {
        file_name: String,
        text: String,
        done: String,
    },
    /// `openGitFileWindow(wsId, sel)`.
    OpenWindow(DiffSelection),
    /// The file window may close now.
    CloseWindow,
    /// Commit File…'s focus on the commit message.
    FocusCommit,
}

/// A delayed step (a `window.setTimeout`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Later {
    /// The editor's "✓ written" goes (1.2 s after the save).
    SavedFlashOff(u64),
    /// The console's copy button's ✓ goes (1.2 s).
    CopiedOff,
    /// A change's "Copied" goes (1.2 s after its path was copied).
    PathCopiedOff(u64),
}

/// Why a request is in flight.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Purpose {
    Status(u64),
    Pr(String),
    Draft,
    SaveDraft {
        message: String,
        then: AfterSave,
    },
    ClearDraft {
        then: AfterClear,
    },
    Diff(u64),
    StageBulk {
        op: StageOp,
        paths: Vec<String>,
    },
    Revert(String),
    Remove {
        path: String,
        untracked: bool,
    },
    StageSingle {
        op: StageOp,
        path: String,
    },
    Remote(RemoteOp),
    PushFor(OpFor),
    CancelSigning,
    UpdateFor,
    PullMerge,
    /// The message request. The TS's handlers are closures of the render
    /// the click was in, so the branch prefix and Commit & Push's files are
    /// that render's however long Claude takes.
    Generate {
        prefix: Option<String>,
        /// Commit & Push's files (`None`: plain Generate).
        combo: Option<Vec<String>>,
    },
    /// `message`: what was sent, which what is typed meanwhile isn't.
    Commit {
        combo: bool,
        message: String,
    },
    Branches(u64),
    Branch {
        op: BranchOp,
        command: String,
    },
    File(u64),
    Old(u64),
    Save {
        path: String,
        text: String,
    },
    Console {
        command: String,
        mutates: bool,
        typed: bool,
    },
    Patch {
        sel: DiffSelection,
        copy: bool,
    },
    Reveal,
}

impl Purpose {
    /// The steps that end what the user started, whatever page shows: the
    /// TS's handlers run on after its page unmounts (GF169).
    fn goes_on(&self) -> bool {
        matches!(
            self,
            Purpose::Generate { .. }
                | Purpose::SaveDraft { .. }
                | Purpose::Commit { .. }
                | Purpose::ClearDraft { .. }
                | Purpose::PushFor(OpFor::Combo)
                | Purpose::Patch { .. }
        )
    }
}

/// The pop-out file window's pick (GitFileWindow.tsx:40): its file, and
/// the mode the user asked for (the URL's, then the Staged / Unstaged
/// toggle's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowPick {
    pub path: String,
    pub preferred: Option<DiffMode>,
}

/// `modeApplies` (GitFileWindow.tsx:12): `mode` still names a real diff of
/// `f`.
pub fn mode_applies(f: &GitFileChange, mode: DiffMode) -> bool {
    if mode == DiffMode::Untracked {
        return f.untracked;
    }
    if f.untracked {
        return false;
    }
    let slot = if mode == DiffMode::Staged {
        &f.index
    } else {
        &f.worktree
    };
    slot != " " && slot != "?"
}

/// The open context menu (`rowMenu`): its row, where it was asked for and
/// where it sits, and the keyboard's place in it.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuState {
    pub file: GitFileChange,
    pub mode: DiffMode,
    pub x: f64,
    pub y: f64,
    pub left: f64,
    pub top: f64,
    /// The focused item of the panel (an index into [`GitPage::menu_items`]).
    pub focus: Option<usize>,
    pub sub_open: bool,
    /// The focused item of the Git submenu.
    pub sub_focus: Option<usize>,
}

/// A key in the open menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Home,
    End,
    Left,
    Right,
    Enter,
}

/// Who asked for a silent push: the combo button or the branch menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpFor {
    Combo,
    Branch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum AfterSave {
    Generate,
    /// Commit these files, ticked at the Commit & Push click.
    Combo(Vec<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterClear {
    Submit,
    Combo,
}

/// The diff pane's fetch (`GitFileView`).
#[derive(Clone, Debug)]
pub struct DiffState {
    pub key: Option<DiffSelection>,
    pub payload: Option<DiffPayload>,
    /// [`Self::payload`]'s diff, parsed once (GF876). An answer with the
    /// same text keeps it, so what was made from it stays.
    pub parsed: Option<Arc<ParsedDiff>>,
    pub loading: bool,
    pub error: Option<String>,
    /// Number of rows currently paged in (`DiffViewer.tsx:40`, CC 2.1.341).
    /// Keyed per `(path, mode)`: preserved across refreshes of the same file,
    /// reset to [`DIFF_ROW_PAGE`] when another file or mode is selected.
    pub row_limit: usize,
    generation: u64,
}

impl Default for DiffState {
    fn default() -> Self {
        DiffState {
            key: None,
            payload: None,
            parsed: None,
            loading: false,
            error: None,
            row_limit: DIFF_ROW_PAGE,
            generation: 0,
        }
    }
}

impl DiffState {
    fn answered(&mut self, payload: DiffPayload) {
        let same = |p: &DiffPayload| p.diff == payload.diff;
        if self.parsed.is_none() || !self.payload.as_ref().is_some_and(same) {
            self.parsed = Some(Arc::new(ParsedDiff::new(&payload.diff)));
        }
        self.payload = Some(payload);
    }
}

/// A number no state had before: two states with the same one are the same.
fn next_revision() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// The checked set, in insertion order (`Array.from(new Set(...))`), and its
/// revision: 0 for a new, empty one.
#[derive(Clone, Debug, Default)]
pub struct Checked(IndexSet<String>, u64);

impl PartialEq for Checked {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for Checked {}

impl Checked {
    pub fn contains(&self, p: &str) -> bool {
        self.0.contains(p)
    }
    pub fn insert(&mut self, p: &str) {
        if !self.contains(p) {
            self.0.insert(p.to_owned());
            self.1 = next_revision();
        }
    }
    pub fn remove(&mut self, p: &str) {
        self.0.shift_remove(p);
        self.1 = next_revision();
    }
    /// [`Self::remove`] for each of `paths`, in one pass.
    fn remove_all(&mut self, paths: &[String]) {
        let gone: HashSet<&String> = paths.iter().collect();
        self.0.retain(|p| !gone.contains(p));
        self.1 = next_revision();
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Changes with the set.
    pub fn revision(&self) -> u64 {
        self.1
    }
    pub fn paths(&self) -> Vec<String> {
        self.0.iter().cloned().collect()
    }
    pub fn clear(&mut self) {
        self.0.clear();
        self.1 = next_revision();
    }
}

/// `runPullWithClaude`'s refusal on a dirty tree (page.tsx:460).
pub const PULL_REFUSED: &str =
    "Pull refused: you have local changes. Commit, stash, or rollback first.";
/// `runStage` with nothing checked (page.tsx:586).
pub const SELECT_FIRST: &str = "Select at least one file first.";
/// `onCommit` with no file (page.tsx:957).
pub const NO_FILES: &str = "select at least one file";

#[derive(Clone, Debug)]
pub struct GitPage {
    scope: Scope,
    poll: StatusPoll,
    pub data: Option<GitStatusPayload>,
    /// Changes with [`Self::data`].
    data_revision: u64,
    pub status_error: Option<String>,
    pub status_loading: bool,
    pub checked: Checked,
    pub selected: Option<DiffSelection>,
    pub busy: Option<Busy>,
    pub op_error: Option<String>,
    pub collapsed_groups: HashSet<GroupKey>,
    pub group_by_directory: bool,
    pub collapsed_dirs: BTreeSet<String>,
    pub deleting_path: Option<String>,
    /// The change whose path the keys just copied (`copiedPath`), and which
    /// copy that was.
    copied_path: Option<(String, u64)>,
    path_copies: u64,
    pub draft_message: String,
    pub pr_badge: Option<PrBadge>,
    pub base_divergence: Option<BaseDivergence>,
    /// The last lookup failed and none before it answered for this branch
    /// (not TS, GF1050), with the comparison with the default branch.
    pub base_unknown: bool,
    pub default_base: Option<BaseDivergence>,
    pr_key: String,
    pr_refresh_key: String,
    pr_nonce: u64,
    pr_timer_id: u64,
    pub console: Console,
    pub diff: DiffState,
    pub commit_box: CommitBox,
    pub branches: BranchSwitcher,
    pub question: Option<Question>,
    /// Questions late replies asked while [`Self::question`] was open: the
    /// TS's `confirm()` blocks, so each is asked after the one before it is
    /// answered. They go with the page.
    waiting: VecDeque<Question>,
    /// The questions answered Yes while something ran (GF247).
    held: VecDeque<Question>,
    question_seq: u64,
    /// `rowMenu`: the change's context menu.
    pub menu: Option<MenuState>,
    /// The diff pane's editor (FileEditor), when the selected file is on
    /// disk.
    pub editor: Option<FileEditor>,
    /// `claudius.git.splitMode`: side by side (`true`) or unified.
    pub split_mode: bool,
    /// `panelWidth`: the changes panel's width (U12g, page.tsx:181).
    pub panel_width: f64,
    /// `boxHeight`: the commit box's dragged height, `None` for its own
    /// three rows (U12g, CommitBox.tsx:128).
    pub commit_box_height: Option<f64>,
    /// The pop-out window's pick, when this page is a file window.
    pub window: Option<WindowPick>,
    /// The `?path=` the user kept the editor's text from.
    declined_path: Option<String>,
    /// `isMac()` (the menu's shortcut hints).
    pub mac: bool,
    editor_seq: u64,
    next_ticket: u64,
    pending: HashMap<u64, Purpose>,
}

/// `branchLabel` (page.tsx:1015): the branch, `<sha> (detached)`, or none.
pub fn branch_label(data: Option<&GitStatusPayload>) -> Option<String> {
    let d = data.filter(|d| d.is_repo)?;
    if let Some(b) = d.branch.as_deref().filter(|b| !b.is_empty()) {
        return Some(b.to_owned());
    }
    d.head
        .as_deref()
        .filter(|h| !h.is_empty())
        .map(|h| format!("{h} (detached)"))
}

/// `aheadBehind` (page.tsx:1582): `↑a ↓b`, none when both are 0.
pub fn ahead_behind(data: Option<&GitStatusPayload>) -> Option<String> {
    let d = data.filter(|d| d.is_repo)?;
    let a = d.ahead.unwrap_or(0.);
    let b = d.behind.unwrap_or(0.);
    if a == 0. && b == 0. {
        return None;
    }
    Some(format!("↑{} ↓{}", js_number(a), js_number(b)))
}

fn commits(n: f64) -> String {
    format!("{} commit{}", js_number(n), if n == 1. { "" } else { "s" })
}

/// The Pull button's title.
pub fn pull_title(behind: f64) -> String {
    if behind > 0. {
        format!("git pull --ff-only · {} behind", commits(behind))
    } else {
        "git pull --ff-only".into()
    }
}

/// The Pull + resolve button's title.
pub fn pull_resolve_title(behind: f64) -> String {
    if behind > 0. {
        format!(
            "git pull (merge) · {} behind. On conflicts, opens Claude Code to resolve.",
            commits(behind)
        )
    } else {
        "git pull (merge). On conflicts, opens Claude Code to resolve.".into()
    }
}

/// The Push button's title.
pub fn push_title(ahead: f64) -> String {
    if ahead > 0. {
        format!("git push · {} ahead", commits(ahead))
    } else {
        "git push (auto-set-upstream when needed)".into()
    }
}

/// `Conflicts in N file(s):\n  a\n  b` (+ `\n\n<output>`).
fn conflicts_output(conflicts: &[String], output: Option<&str>) -> String {
    let list: Vec<String> = conflicts.iter().map(|p| format!("  {p}")).collect();
    let mut s = format!(
        "Conflicts in {} file(s):\n{}",
        conflicts.len(),
        list.join("\n")
    );
    if let Some(o) = output.filter(|o| !o.is_empty()) {
        s.push_str("\n\n");
        s.push_str(o);
    }
    s
}

/// `message`, then `\n\n<output>` when there is one.
fn with_output(message: &str, output: Option<&str>) -> String {
    match output.filter(|o| !o.is_empty()) {
        Some(o) => format!("{message}\n\n{o}"),
        None => message.to_owned(),
    }
}

/// How one conflict differs from a text with markers (not TS, GF735).
fn conflict_note(status: Option<&GitStatusPayload>, path: &str, rebase: bool) -> &'static str {
    let Some(d) = status else { return "" };
    if d.more.submodules.iter().any(|s| s == path) {
        return " (a submodule: no markers. Choose the commit it should be at, check that out inside it, then `git add` it)";
    }
    let Some(f) = d.files.iter().find(|f| f.path == path) else {
        return "";
    };
    // In a rebase "ours" is the branch it goes onto.
    match (f.index.as_str(), f.worktree.as_str(), rebase) {
        ("D", "D", _) => " (deleted on both sides: no markers. `git rm` it)",
        ("D", "U", false) | ("U", "D", true) => {
            " (deleted on my branch, changed on the other: no markers. Keep it with `git add`, or delete it with `git rm`)"
        }
        ("U", "D", false) | ("D", "U", true) => {
            " (changed on my branch, deleted on the other: no markers. Keep it with `git add`, or delete it with `git rm`)"
        }
        ("A", "U", _) | ("U", "A", _) => {
            " (only one side has it under this name, maybe after a rename: no markers. Keep it with `git add`, or delete it with `git rm`)"
        }
        _ => "",
    }
}

const RESOLVE_STEPS: [&str; 7] = [
    "Please resolve them. For each file:",
    "  1. Read the file and find the conflict markers (<<<<<<<, =======, >>>>>>>).",
    "  2. Decide which side to keep — or how to combine — based on the intent of each change.",
    "  3. Remove the conflict markers and write the resolved content back.",
    "  4. Run `git add <file>` to mark it as resolved.",
    "A file without markers was deleted, renamed or isn't text: `git status` says which. Decide which side is right, and don't write markers into it.",
    "",
];

/// `runPullWithClaude`'s prompt (page.tsx:506) and `buildConflictPrompt`
/// (page.tsx:1133), with merge verbs or rebase verbs.
///
/// Not TS: the paths lead there from the workspace's folder, where the chat
/// starts (GF713), and what has no markers is named (GF735).
pub fn conflict_prompt(c: &Conflicts, status: Option<&GitStatusPayload>) -> String {
    let rebase = matches!(c.from, ConflictOf::Rebase(_));
    let files: Vec<String> = c
        .paths
        .iter()
        .map(|p| {
            let path = status.map_or_else(|| p.clone(), |d| d.more.from_workspace(p));
            let path = claudius_core::reminders::listed_name(&path);
            format!("- {path}{}", conflict_note(status, p, rebase))
        })
        .collect();
    let intro = match &c.from {
        ConflictOf::Pull => {
            "I just ran `git pull` in this workspace and there are merge conflicts in the following file(s):".to_owned()
        }
        ConflictOf::Merge(name) => format!(
            "I just ran `git merge {name}` in this workspace and there are merge conflicts in the following file(s):"
        ),
        ConflictOf::Rebase(label) => format!(
            "I just ran a rebase ({label}) in this workspace and there are conflicts in the following file(s):"
        ),
    };
    let finalise: &[&str] = match &c.from {
        ConflictOf::Rebase(_) => &[
            "Important constraints:",
            "  - Do NOT run `git rebase --abort` or otherwise revert the rebase.",
            "  - After staging the fixes for the current step, run `git rebase --continue`.",
            "  - Subsequent commits in the rebase may surface more conflicts — repeat the process for each.",
            "  - Stop once `git status` reports the rebase is finished (no in-progress rebase).",
        ],
        from => &[
            "Important constraints:",
            if *from == ConflictOf::Pull {
                "  - Do NOT run `git merge --abort` or otherwise revert the pull."
            } else {
                "  - Do NOT run `git merge --abort` or otherwise revert the merge."
            },
            "  - Do NOT run `git commit`. I will review the staged resolution and commit it myself in the Git UI.",
            "  - Stop once every conflicted file has been staged.",
        ],
    };
    let mut lines = vec![intro, String::new(), files.join("\n"), String::new()];
    lines.extend(
        RESOLVE_STEPS
            .iter()
            .chain(finalise)
            .map(|s| (*s).to_owned()),
    );
    lines.join("\n")
}

/// `/?new=1&prompt=<encodeURIComponent(prompt)>`.
pub fn new_chat_url(prompt: &str) -> String {
    format!("/?new=1&prompt={}", encode_uri_component(prompt))
}

/// `git push <remote> --delete <branch>` for `origin/x` (page.tsx:1432).
pub fn remote_delete_command(name: &str) -> String {
    match name.find('/') {
        Some(i) if i > 0 => format!("git push {} --delete {}", &name[..i], &name[i + 1..]),
        _ => format!("git push origin --delete {name}"),
    }
}

impl GitPage {
    /// The page mounted for `scope`: the first status poll and the draft
    /// load (`useGitStatus`'s and the draft effect's first runs).
    pub fn new(scope: Scope) -> (GitPage, Vec<Out>) {
        let mut page = GitPage {
            commit_box: CommitBox::new(&scope.id, "", None),
            scope,
            poll: StatusPoll::new(GIT_POLL_INTERVAL_MS),
            data: None,
            data_revision: 0,
            status_error: None,
            status_loading: false,
            checked: Checked::default(),
            selected: None,
            busy: None,
            op_error: None,
            collapsed_groups: HashSet::new(),
            group_by_directory: false,
            collapsed_dirs: BTreeSet::new(),
            deleting_path: None,
            copied_path: None,
            path_copies: 0,
            draft_message: String::new(),
            pr_badge: None,
            base_divergence: None,
            base_unknown: false,
            default_base: None,
            pr_key: String::new(),
            pr_refresh_key: String::new(),
            pr_nonce: 0,
            pr_timer_id: 0,
            console: Console::default(),
            diff: DiffState::default(),
            branches: BranchSwitcher::default(),
            question: None,
            waiting: VecDeque::new(),
            held: VecDeque::new(),
            question_seq: 0,
            menu: None,
            editor: None,
            split_mode: true,
            panel_width: crate::resize::PANEL_DEFAULT,
            commit_box_height: None,
            window: None,
            declined_path: None,
            mac: cfg!(target_os = "macos"),
            editor_seq: 0,
            next_ticket: 0,
            pending: HashMap::new(),
        };
        page.console.cwd = Some(page.scope.root_path.clone());
        let mut out = Vec::new();
        if let Some(id) = page.poll.run(false) {
            out.push(page.send(Purpose::Status(id), Req::Status));
        }
        out.push(page.send(Purpose::Draft, Req::GetDraft));
        (page, out)
    }

    /// The pop-out file window (`GitFileWindow`) for `path`: the status
    /// poll only (no draft, no badge); the shown mode follows the status.
    pub fn new_window(
        scope: Scope,
        path: &str,
        preferred: Option<DiffMode>,
    ) -> (GitPage, Vec<Out>) {
        let (mut page, _) = GitPage::new(scope);
        page.pending.clear();
        page.poll = StatusPoll::new(GIT_POLL_INTERVAL_MS);
        page.window = Some(WindowPick {
            path: path.into(),
            preferred,
        });
        let mut out = Vec::new();
        if path.is_empty() {
            return (page, out);
        }
        if let Some(id) = page.poll.run(false) {
            out.push(page.send(Purpose::Status(id), Req::Status));
        }
        (page, out)
    }

    /// The file window's `file` and the mode it shows (GitFileWindow.tsx:41).
    pub fn window_target(&self) -> Option<(GitFileChange, DiffMode)> {
        let pick = self.window.as_ref()?;
        let file = self
            .data
            .as_ref()?
            .files
            .iter()
            .find(|f| f.path == pick.path)?;
        let mode = match pick.preferred {
            Some(m) if mode_applies(file, m) => m,
            _ => changes::default_diff_mode(file),
        };
        Some((file.clone(), mode))
    }

    /// A file page with no `?path=`: `useGitStatus(path ? wsId : null)`
    /// polls nothing (GitFileWindow.tsx:35).
    fn window_idle(&self) -> bool {
        self.window.as_ref().is_some_and(|w| w.path.is_empty())
    }

    /// The status a file page shows: none without a path (the hook's `data`
    /// is derived null for a null workspace id, useGitStatus.ts:139), the
    /// loaded one otherwise, kept for when a path comes back.
    pub fn window_data(&self) -> Option<&GitStatusPayload> {
        if self.window_idle() {
            return None;
        }
        self.data.as_ref()
    }

    /// The route's `?path=` changed on the same workspace (U31): Next keeps
    /// the page across a search-param change, so this is a new `path` prop,
    /// not a new page. The preferred mode stays (`useState(initialMode)`
    /// ignores a new `?mode=`); the poll stops while there is no path and
    /// starts again with one (the hook's effect, keyed on `path ? wsId :
    /// null`); the shown file follows the status already loaded.
    pub fn set_window_path(&mut self, path: &str) -> Vec<Out> {
        let Some(pick) = self.window.as_ref() else {
            return Vec::new();
        };
        if pick.path == path {
            self.declined_path = None;
            return Vec::new();
        }
        if self.declined_path.as_deref() == Some(path) {
            return Vec::new();
        }
        if let Some(question) = self.discard_question(Some(path)) {
            return self.ask(question, Then::ShowPath(path.into()));
        }
        self.declined_path = None;
        let was_idle = pick.path.is_empty();
        if let Some(pick) = self.window.as_mut() {
            pick.path = path.into();
        }
        let mut out = Vec::new();
        if path.is_empty() {
            self.poll.stop();
        } else if was_idle && let Some(id) = self.poll.run(false) {
            out.push(self.send(Purpose::Status(id), Req::Status));
        }
        self.data_changed(&mut out);
        out
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// The same workspace with a new name, root or prefix config (the
    /// `active` record re-read): the prefix follows (page.tsx:1578).
    pub fn set_scope(&mut self, scope: Scope) {
        debug_assert_eq!(scope.id, self.scope.id);
        self.scope = scope;
        self.console.cwd = Some(self.scope.root_path.clone());
        self.sync_commit_box();
    }

    /// Unmount: nothing in flight counts any more.
    pub fn dispose(&mut self) {
        self.poll.dispose();
        self.held.clear();
        self.pending.retain(|_, p| p.goes_on());
    }

    /// The workspace's draft changed outside this page.
    pub fn drafted(&mut self, message: &str) {
        self.draft_message = message.to_owned();
        self.sync_commit_box();
    }

    /// Whether a left page still has a step of Generate, Commit, Commit &
    /// Push or a patch on its way (GF169).
    pub fn goes_on(&self) -> bool {
        !self.pending.is_empty()
    }

    /// [`Self::reply`] on a page that was left: only what goes on.
    pub fn reply_left(&mut self, ticket: u64, reply: Reply) -> Vec<Out> {
        let mut outs = self.reply(ticket, reply);
        self.dispose();
        outs.retain(|o| match o {
            Out::Send(ticket, _) => self.pending.contains_key(ticket),
            Out::Clipboard(_) | Out::SavePatch { .. } => true,
            _ => false,
        });
        outs
    }

    fn send(&mut self, purpose: Purpose, req: Req) -> Out {
        self.next_ticket += 1;
        self.pending.insert(self.next_ticket, purpose);
        Out::Send(self.next_ticket, req)
    }

    // ---- derived ----------------------------------------------------------

    pub fn is_repo(&self) -> bool {
        self.data.as_ref().is_some_and(|d| d.is_repo)
    }

    pub fn branch_label(&self) -> Option<String> {
        branch_label(self.data.as_ref())
    }

    pub fn detached(&self) -> bool {
        self.data.as_ref().is_some_and(|d| {
            d.branch.as_deref().unwrap_or_default().is_empty()
                && d.head.as_deref().is_some_and(|h| !h.is_empty())
        })
    }

    pub fn ahead(&self) -> f64 {
        self.data
            .as_ref()
            .filter(|d| d.is_repo)
            .and_then(|d| d.ahead)
            .unwrap_or(0.)
    }

    pub fn behind(&self) -> f64 {
        self.data
            .as_ref()
            .filter(|d| d.is_repo)
            .and_then(|d| d.behind)
            .unwrap_or(0.)
    }

    /// The chip about the base branch, if there is something to say.
    pub fn base_chip(&self) -> Option<BaseChip> {
        if self.base_unknown {
            return Some(pr_badge::unknown_base_chip(self.default_base.as_ref()));
        }
        self.base_divergence
            .as_ref()
            .and_then(pr_badge::base_divergence_chip)
    }

    /// `commitPrefix` (page.tsx:1578).
    pub fn commit_prefix(&self) -> Option<String> {
        let d = self.data.as_ref().filter(|d| d.is_repo)?;
        render_commit_prefix(d.branch.as_deref(), self.scope.commit_prefix.as_ref())
    }

    pub fn data_revision(&self) -> u64 {
        self.data_revision
    }

    pub fn groups(&self) -> Grouped {
        changes::group_files(self.data.as_ref().map_or(&[][..], |d| &d.files))
    }

    /// A patch's file is written: the console says `done` (the TS says it
    /// when the browser's download starts, GF186).
    pub fn patch_saved(&mut self, done: &str) -> Vec<Out> {
        self.console.push("create patch", ConsoleStatus::Info, done);
        Vec::new()
    }

    /// A patch's file couldn't be written.
    pub fn patch_not_saved(&mut self, why: &str) -> Vec<Out> {
        self.op_error = Some(format!("Couldn't save the patch: {why}"));
        Vec::new()
    }

    /// The header checkbox: `Some(true)` all visible checked, `None` some.
    pub fn all_checked(&self) -> Option<bool> {
        let g = self.groups();
        let n = g.visible_len();
        let k = g
            .visible()
            .filter(|f| self.checked.contains(&f.path))
            .count();
        if n > 0 && k == n {
            Some(true)
        } else if k > 0 {
            None
        } else {
            Some(false)
        }
    }

    pub fn selected_file(&self) -> Option<&crate::types::GitFileChange> {
        let sel = self.selected.as_ref()?;
        self.data
            .as_ref()?
            .files
            .iter()
            .find(|f| f.path == sel.path)
    }

    /// The diff header's Staged / Unstaged toggle (GitFileView.tsx:113).
    pub fn needs_mode_toggle(&self) -> bool {
        let Some(sel) = &self.selected else {
            return false;
        };
        sel.mode != DiffMode::Untracked
            && self.selected_file().is_some_and(|f| {
                changes::is_partial_stage(f) || (f.index == "A" && f.worktree == "D")
            })
    }

    /// The error banner's line: the status error first.
    pub fn banner(&self) -> Option<&str> {
        self.status_error
            .as_deref()
            .or(self.op_error.as_deref())
            .map(crate::console::first_line)
    }

    /// The header's sync and stage buttons (`!wsId || busy != null || …`).
    pub fn sync_enabled(&self) -> bool {
        self.busy.is_none() && self.is_repo()
    }

    pub fn stage_enabled(&self) -> bool {
        self.busy.is_none() && !self.checked.is_empty()
    }

    // ---- the status -------------------------------------------------------

    /// `refresh()`: the spinner, and a poll that supersedes a running one.
    /// A file page without a path has no poll to run (`runRef.current` is
    /// null under `useGitStatus(null)`): the spinner only, as the TS.
    ///
    /// CC 2.1.348 (`943dad22`): also bumps `pr_nonce` so the base-divergence /
    /// PR chips re-read after every explicit refresh (e.g. a Fetch that moved
    /// `origin/main` without changing `git status`).
    pub fn refresh(&mut self) -> Vec<Out> {
        self.status_loading = true;
        if self.window_idle() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if self.window.is_none() {
            self.pr_nonce += 1;
            self.sync_pr_status(&mut out);
        }
        if let Some(id) = self.poll.run(true) {
            out.push(self.send(Purpose::Status(id), Req::Status));
        }
        out
    }

    pub fn timer_fired(&mut self, timer: u64, visible: bool) -> Vec<Out> {
        match self.poll.tick(timer, visible) {
            Some(id) => vec![self.send(Purpose::Status(id), Req::Status)],
            None => Vec::new(),
        }
    }

    /// Periodic 1-minute PR / base-divergence repoll (`943dad22`): re-arms
    /// itself and fetches `pr-status` when the window is visible.
    pub fn pr_timer_fired(&mut self, timer: u64, visible: bool) -> Vec<Out> {
        if self.window.is_some() || self.pr_timer_id != timer || self.pr_refresh_key.is_empty() {
            return Vec::new();
        }
        self.pr_timer_id += 1;
        let mut out = vec![Out::ArmPr {
            timer: self.pr_timer_id,
            ms: PR_STATUS_REPOLL_MS,
        }];
        if visible {
            out.push(self.send(Purpose::Pr(self.pr_refresh_key.clone()), Req::PrStatus));
        }
        out
    }

    /// The window came back to the front (`visibilitychange`; a file page
    /// without a path has no listener).
    pub fn became_visible(&mut self) -> Vec<Out> {
        if self.window_idle() {
            return Vec::new();
        }
        match self.poll.visible() {
            Some(id) => vec![self.send(Purpose::Status(id), Req::Status)],
            None => Vec::new(),
        }
    }

    fn status_answered(
        &mut self,
        id: u64,
        result: Result<GitStatusPayload, String>,
        took: f64,
    ) -> Vec<Out> {
        if !self.poll.is_current(id) {
            return Vec::new();
        }
        let mut out = Vec::new();
        match result {
            Ok(payload) => {
                self.data = Some(payload);
                self.data_revision = next_revision();
                self.status_error = None;
                self.data_changed(&mut out);
            }
            Err(e) => self.status_error = Some(e),
        }
        self.status_loading = false;
        if let Some((timer, ms)) = self.poll.settled(id, took) {
            out.push(Out::Arm { timer, ms });
        }
        out
    }

    /// `lastData !== data` (page.tsx:367): stale checks and a gone
    /// selection drop; the PR key and the prefix follow the branch.
    fn data_changed(&mut self, out: &mut Vec<Out>) {
        if self.window.is_some() {
            let sel = self
                .window_target()
                .map(|(f, mode)| DiffSelection::new(&f.path, mode));
            if sel != self.selected && !(sel.is_none() && self.unsaved_file().is_some()) {
                self.select(sel, out);
            }
            self.sync_editor(out);
            return;
        }
        let present: HashSet<String> = self
            .data
            .as_ref()
            .map(|d| d.files.iter().map(|f| f.path.clone()).collect())
            .unwrap_or_default();
        self.checked.0.retain(|p| present.contains(p));
        if self
            .selected
            .as_ref()
            .is_some_and(|s| !present.contains(&s.path))
        {
            self.deselect(out);
        }
        self.sync_pr_status(out);
        self.sync_commit_box();
        self.sync_editor(out);
    }

    /// CC 2.1.348 (`01155ad0`, `943dad22`): clear PR badge and base divergence
    /// when the branch/repo changes, and re-fetch `pr-status` (re-arming the
    /// 60s repoll) whenever the branch, upstream counts, or explicit refresh
    /// nonce moves.
    fn sync_pr_status(&mut self, out: &mut Vec<Out>) {
        let key = match &self.data {
            Some(d) if d.is_repo => format!(
                "{}|{}",
                self.scope.id,
                d.branch.as_deref().unwrap_or_default()
            ),
            _ => String::new(),
        };
        if key != self.pr_key {
            self.pr_key = key;
            self.pr_badge = None;
            self.base_divergence = None;
            self.base_unknown = false;
            self.default_base = None;
        }
        let refresh_key = if self.pr_key.is_empty() {
            String::new()
        } else {
            let ahead = self.data.as_ref().and_then(|d| d.ahead).unwrap_or(0.);
            let behind = self.data.as_ref().and_then(|d| d.behind).unwrap_or(0.);
            format!(
                "{}|{}|{}|{}",
                self.pr_key,
                js_number(ahead),
                js_number(behind),
                self.pr_nonce
            )
        };
        if refresh_key != self.pr_refresh_key {
            self.pr_refresh_key = refresh_key.clone();
            self.pr_timer_id += 1;
            if !refresh_key.is_empty() {
                out.push(self.send(Purpose::Pr(refresh_key), Req::PrStatus));
                out.push(Out::ArmPr {
                    timer: self.pr_timer_id,
                    ms: PR_STATUS_REPOLL_MS,
                });
            }
        }
    }

    fn sync_commit_box(&mut self) {
        let prefix = self.commit_prefix();
        let draft = self.draft_message.clone();
        let id = self.scope.id.clone();
        self.commit_box.sync(&id, &draft, prefix.as_deref());
    }

    // ---- selection and checks ---------------------------------------------

    /// `setSelected`: a new key resets and refetches the diff.
    /// With unsaved text of another file in the editor, it asks first.
    pub fn select_change(&mut self, sel: Option<DiffSelection>) -> Vec<Out> {
        if let Some(question) = self.discard_question(sel.as_ref().map(|s| s.path.as_str())) {
            return self.ask(question, Then::Select(sel));
        }
        let mut out = Vec::new();
        self.select(sel, &mut out);
        out
    }

    /// The file with unsaved text in the editor.
    pub fn unsaved_file(&self) -> Option<&str> {
        let e = self.editor.as_ref().filter(|e| e.dirty())?;
        Some(&e.path)
    }

    /// What to ask before the editor shows `path` (or nothing) instead.
    fn discard_question(&self, path: Option<&str>) -> Option<String> {
        let file = self.unsaved_file().filter(|f| Some(*f) != path)?;
        Some(claudius_dialog::discard_question(&[file]))
    }

    /// The file window is about to close: whether it has to wait for an
    /// answer.
    pub fn ask_close(&mut self) -> bool {
        let Some(question) = self.discard_question(None) else {
            return false;
        };
        self.ask(question, Then::CloseWindow);
        true
    }

    /// No file selected any more, unless its unsaved text would go (GF366):
    /// [`Self::editor_left`] says so then.
    fn deselect(&mut self, out: &mut Vec<Out>) {
        if self.unsaved_file().is_none() {
            self.select(None, out);
        }
    }

    /// The editor holds unsaved text of a file that left the change list (the
    /// TS closes it).
    pub fn editor_left(&self) -> bool {
        self.data.is_some() && self.unsaved_file().is_some() && !self.can_edit()
    }

    /// The selection and its editor, when it has unsaved text, to keep while
    /// the page isn't shown.
    pub fn take_unsaved(&mut self) -> Option<Unsaved> {
        self.unsaved_file()?;
        Some(Unsaved {
            sel: self.selected.clone()?,
            editor: self.editor.take()?,
        })
    }

    /// What [`Self::take_unsaved`] kept, on a page just made.
    pub fn restore(&mut self, kept: Unsaved) -> Vec<Out> {
        let mut e = kept.editor;
        e.saving = false;
        e.saved_flash = false;
        self.editor_seq = self.editor_seq.max(e.file_generation).max(e.old_generation);
        self.editor = Some(e);
        let mut out = Vec::new();
        self.select(Some(kept.sel), &mut out);
        out
    }

    fn select(&mut self, sel: Option<DiffSelection>, out: &mut Vec<Out>) {
        self.selected = sel.clone();
        let Some(sel) = sel else {
            self.diff = DiffState {
                generation: self.diff.generation + 1,
                ..DiffState::default()
            };
            self.sync_editor(out);
            return;
        };
        self.sync_editor(out);
        if self.diff.key.as_ref() == Some(&sel) {
            return;
        }
        let generation = self.diff.generation + 1;
        self.diff = DiffState {
            key: Some(sel.clone()),
            payload: None,
            parsed: None,
            loading: true,
            error: None,
            row_limit: DIFF_ROW_PAGE,
            generation,
        };
        out.push(self.send(
            Purpose::Diff(generation),
            Req::Diff {
                path: sel.path,
                mode: sel.mode,
            },
        ));
    }

    /// Page in one more [`DIFF_ROW_PAGE`] of rows in the read-only diff viewer
    /// (`DiffViewer.tsx:110`, CC 2.1.341).
    pub fn diff_show_more(&mut self) {
        self.diff.row_limit = self.diff.row_limit.saturating_add(DIFF_ROW_PAGE);
    }

    /// Expand the read-only diff viewer to show all `total` rows
    /// (`DiffViewer.tsx:124`, CC 2.1.341).
    pub fn diff_show_all(&mut self, total: usize) {
        self.diff.row_limit = total;
    }

    /// Refetch the currently selected diff without resetting its paged-in
    /// [`DiffState::row_limit`] (`5b8a6057`). Nothing in the app asks for it
    /// (neither does the web page): the tests read a diff again with it.
    pub fn refresh_diff(&mut self) -> Vec<Out> {
        let Some(sel) = self.diff.key.clone() else {
            return Vec::new();
        };
        self.diff.generation += 1;
        let generation = self.diff.generation;
        self.diff.loading = true;
        self.diff.error = None;
        vec![self.send(
            Purpose::Diff(generation),
            Req::Diff {
                path: sel.path,
                mode: sel.mode,
            },
        )]
    }

    /// ↑ / ↓ in the list.
    pub fn step(&mut self, down: bool) -> Vec<Out> {
        let order = changes::nav_order(
            &self.groups(),
            self.group_by_directory,
            &self.collapsed_groups,
            &self.collapsed_dirs,
        );
        match changes::step_selection(&order, self.selected.as_ref(), down) {
            Some(next) => self.select_change(Some(next)),
            None => Vec::new(),
        }
    }

    /// The diff header's Staged / Unstaged toggle (the file window's sets
    /// its preferred mode, `onModeChange={setPreferredMode}`).
    pub fn set_diff_mode(&mut self, mode: DiffMode) -> Vec<Out> {
        if let Some(pick) = self.window.as_mut() {
            pick.preferred = Some(mode);
            let mut out = Vec::new();
            self.data_changed(&mut out);
            return out;
        }
        match self.selected.clone() {
            Some(s) => self.select_change(Some(DiffSelection { mode, ..s })),
            None => Vec::new(),
        }
    }

    pub fn toggle_check(&mut self, path: &str, next: bool) {
        if next {
            self.checked.insert(path);
        } else {
            self.checked.remove(path);
        }
    }

    /// `onToggleAll` (page.tsx:395): every path of `data.files` (the hidden
    /// `AD` entries too, as the TS does), or none.
    pub fn toggle_all(&mut self, next: bool) {
        let Some(d) = &self.data else { return };
        if next {
            self.checked = Checked::default();
            for f in &d.files {
                self.checked.insert(&f.path);
            }
        } else {
            self.checked.clear();
        }
    }

    /// A folder's checkbox: every file under it to `next`.
    pub fn toggle_dir(&mut self, file_paths: &[String], next: bool) {
        if !next {
            return self.checked.remove_all(file_paths);
        }
        for p in file_paths {
            self.checked.insert(p);
        }
    }

    pub fn toggle_group(&mut self, g: GroupKey) {
        if !self.collapsed_groups.remove(&g) {
            self.collapsed_groups.insert(g);
        }
    }

    pub fn toggle_dir_collapsed(&mut self, key: &str) {
        if !self.collapsed_dirs.remove(key) {
            self.collapsed_dirs.insert(key.to_owned());
        }
    }

    // ---- questions --------------------------------------------------------

    fn new_question(&mut self, message: String, then: Then) -> Question {
        self.question_seq += 1;
        Question {
            id: self.question_seq,
            message,
            then,
        }
    }

    /// A question a click or a key asks. The open `confirm()` takes every
    /// click and key, so none can ask another behind it.
    fn ask(&mut self, message: String, then: Then) -> Vec<Out> {
        if self.question.is_none() {
            self.question = Some(self.new_question(message, then));
        }
        Vec::new()
    }

    /// A question a reply asks: after the open one's answer, if there is
    /// one (`confirm()` blocks the page, so the TS reads the reply then).
    fn ask_after(&mut self, message: String, then: Then) -> Vec<Out> {
        let q = self.new_question(message, then);
        if self.question.is_none() {
            self.question = Some(q);
        } else {
            self.waiting.push_back(q);
        }
        Vec::new()
    }

    /// The answer to question `id`, the one the dialog drew: nothing once
    /// that one is answered, so it can't answer the next.
    pub fn answer_to(&mut self, id: u64, yes: bool) -> Vec<Out> {
        if self.question.as_ref().is_none_or(|q| q.id != id) {
            return Vec::new();
        }
        self.answer(yes)
    }

    /// The open question's answer; then the next waiting one is asked.
    pub fn answer(&mut self, yes: bool) -> Vec<Out> {
        let Some(q) = self.question.take() else {
            return Vec::new();
        };
        let outs = self.answered(q, yes);
        if self.question.is_none() {
            self.question = self.waiting.pop_front();
        }
        outs
    }

    fn at_work(&self) -> bool {
        self.busy.is_some() || self.deleting_path.is_some()
    }

    fn answered(&mut self, q: Question, yes: bool) -> Vec<Out> {
        if !yes {
            if let Then::ForceDelete { error, .. } = &q.then {
                self.branches.force_declined(error);
            }
            if let Then::ShowPath(path) = q.then {
                self.declined_path = Some(path);
            }
            return Vec::new();
        }
        // `confirm()` blocks the page, so nothing starts behind the TS's. Here
        // a commit's next step may have: what would change files or the
        // branch under it goes after it (GF247).
        if self.at_work()
            && matches!(
                q.then,
                Then::Discard(_)
                    | Then::Rollback(_)
                    | Then::Remove { .. }
                    | Then::Remote(_)
                    | Then::Push(_)
                    | Then::PullWithClaude
            )
        {
            self.held.push_back(q);
            return Vec::new();
        }
        match q.then {
            Then::Select(sel) => {
                self.drop_edit();
                self.select_change(sel)
            }
            Then::ShowPath(path) => {
                self.drop_edit();
                self.set_window_path(&path)
            }
            Then::CloseWindow => {
                self.drop_edit();
                vec![Out::CloseWindow]
            }
            Then::Discard(paths) => self.stage_now(StageOp::Discard, paths),
            Then::Remote(op) => self.remote_now(op),
            Then::PullWithClaude => self.pull_merge_now(),
            Then::Remove { path, untracked } => self.remove_now(path, untracked),
            Then::Rollback(path) => self.revert_single(&path),
            Then::Push(branch) => self.push_now(Purpose::Remote(RemoteOp::Push), Some(branch)),
            Then::Resolve(c) => {
                let prompt = conflict_prompt(&c, self.data.as_ref());
                vec![Out::Navigate(new_chat_url(&prompt))]
            }
            Then::DeleteLocal(name) => {
                let op = self.branches.begin_delete_local(&name, false);
                self.branch_op(op)
            }
            Then::ForceDelete { name, .. } => {
                let op = self.branches.begin_delete_local(&name, true);
                self.branch_op(op)
            }
            Then::DeleteRemote(name) => {
                let op = self.branches.begin_delete_remote(&name);
                self.branch_op(op)
            }
            Then::Shelve(file) => self.run_console_command(&menu::shelve_command(&file), false),
            Then::AbortOperation(op) => {
                self.console.open = true;
                self.run_console_command(&format!("git {op} --abort"), false)
            }
        }
    }

    // ---- stage / unstage / discard ----------------------------------------

    /// The header's Stage / Unstage / Rollback (`runStage`, page.tsx:582).
    pub fn run_stage(&mut self, op: StageOp) -> Vec<Out> {
        let paths = self.checked.paths();
        if paths.is_empty() {
            self.op_error = Some(SELECT_FIRST.into());
            return Vec::new();
        }
        if op == StageOp::Discard {
            let n = paths.len();
            return self.ask(
                format!(
                    "Discard local changes in {n} file{}? This cannot be undone.",
                    plural(n)
                ),
                Then::Discard(paths),
            );
        }
        self.stage_now(op, paths)
    }

    fn stage_now(&mut self, op: StageOp, paths: Vec<String>) -> Vec<Out> {
        self.busy = Some(Busy::of_stage(op));
        self.op_error = None;
        vec![self.send(
            Purpose::StageBulk {
                op,
                paths: paths.clone(),
            },
            Req::Stage { paths, op },
        )]
    }

    /// Whether `path` is listed as a submodule.
    fn is_submodule(&self, path: &str) -> bool {
        self.data
            .as_ref()
            .is_some_and(|d| d.more.submodules.iter().any(|s| s == path))
    }

    /// What this page doesn't do to a submodule (GF712): the reason, in the
    /// banner.
    fn refuse_submodule(&mut self, path: &str) -> bool {
        // git lists files one by one, a folder only when it is a repository.
        let refused = path.ends_with('/') || self.is_submodule(path);
        if refused {
            self.op_error = Some(format!(
                "{path} is a git repository of its own. Use git in that folder: its changes aren't saved here."
            ));
        }
        refused
    }

    /// The row's revert once its question is answered (`runRevertSingle`,
    /// page.tsx:651). Not TS (GF634): the button asks first
    /// ([`Self::revert_row`]), as nothing brings the edits back,
    /// and a list that moved or a second click could mean another row.
    pub fn revert_single(&mut self, path: &str) -> Vec<Out> {
        if self.busy.is_some() || self.deleting_path.is_some() {
            return Vec::new();
        }
        self.deleting_path = Some(path.into());
        self.op_error = None;
        vec![self.send(
            Purpose::Revert(path.into()),
            Req::Stage {
                paths: vec![path.into()],
                op: StageOp::Discard,
            },
        )]
    }

    /// The row's delete (`runRemoveSingle`, page.tsx:696): asks first.
    pub fn remove_single(&mut self, path: &str) -> Vec<Out> {
        if self.busy.is_some() || self.deleting_path.is_some() {
            return Vec::new();
        }
        if self.refuse_submodule(path) {
            return Vec::new();
        }
        let file = self
            .data
            .as_ref()
            .and_then(|d| d.files.iter().find(|f| f.path == path));
        let untracked = file.is_some_and(|f| f.untracked);
        // Not TS (GF712): what goes that no commit has.
        let edited =
            file.is_some_and(|f| f.worktree != "D" && !(f.index == "D" && f.worktree == " "));
        let message = if untracked {
            format!("Delete {path} from disk? This cannot be undone.")
        } else if edited {
            format!(
                "Delete {path} with its uncommitted changes? They are lost for good. Runs `git rm` — stages the deletion, ready to commit."
            )
        } else {
            format!("Delete {path}? Runs `git rm` — stages the deletion, ready to commit.")
        };
        self.ask(
            message,
            Then::Remove {
                path: path.into(),
                untracked,
            },
        )
    }

    fn remove_now(&mut self, path: String, untracked: bool) -> Vec<Out> {
        self.deleting_path = Some(path.clone());
        self.op_error = None;
        vec![self.send(
            Purpose::Remove {
                path: path.clone(),
                untracked,
            },
            Req::Stage {
                paths: vec![path],
                op: StageOp::Remove,
            },
        )]
    }

    /// The Delete / Backspace key on the selected row.
    pub fn delete_key(&mut self) -> Vec<Out> {
        match self.selected.clone() {
            Some(s) => self.remove_single(&s.path),
            None => Vec::new(),
        }
    }

    /// Per-file stage / unstage (`runStageSingle`, the context menu's;
    /// U12b's menu calls it).
    pub fn stage_single(&mut self, op: StageOp, path: &str) -> Vec<Out> {
        if self.busy.is_some() {
            return Vec::new();
        }
        self.busy = Some(Busy::of_stage(op));
        self.op_error = None;
        vec![self.send(
            Purpose::StageSingle {
                op,
                path: path.into(),
            },
            Req::Stage {
                paths: vec![path.into()],
                op,
            },
        )]
    }

    /// The row's revert button: one row at a time, and it asks (not TS,
    /// GF634).
    pub fn revert_row(&mut self, path: &str) -> Vec<Out> {
        if self.busy.is_some() || self.deleting_path.is_some() {
            return Vec::new();
        }
        self.rollback_with_confirm(path)
    }

    /// "Rollback…" (`rollbackWithConfirm`): tracked files only.
    pub fn rollback_with_confirm(&mut self, path: &str) -> Vec<Out> {
        if self.refuse_submodule(path) {
            return Vec::new();
        }
        let Some(file) = self
            .data
            .as_ref()
            .and_then(|d| d.files.iter().find(|f| f.path == path))
            .filter(|f| !f.untracked)
        else {
            return Vec::new();
        };
        // Not TS (GF252): a new file has no HEAD version, and stays.
        let new = |c: &str| matches!(c, "A" | "C");
        let message = if new(&file.index) || new(&file.worktree) {
            format!("Rollback {path}? It is a new file: it is unstaged and stays on disk.")
        } else {
            format!("Rollback {path}? Local changes are discarded and the HEAD version restored.")
        };
        self.ask(message, Then::Rollback(path.into()))
    }

    // ---- an open merge or rebase (not TS, GF729) ---------------------------

    /// The merge, rebase, … that is still open, as its git command.
    pub fn open_operation(&self) -> Option<&'static str> {
        self.data.as_ref()?.open_operation()
    }

    /// Continue: git refuses it while a file is unresolved, and its message
    /// lands in the console. `core.editor` keeps it from waiting for an
    /// editor.
    pub fn continue_operation(&mut self) -> Vec<Out> {
        let Some(op) = self.open_operation().filter(|_| self.busy.is_none()) else {
            return Vec::new();
        };
        self.console.open = true;
        let command = format!("git -c core.editor=true {op} --continue");
        vec![self.send(
            Purpose::Console {
                command: command.clone(),
                mutates: true,
                typed: false,
            },
            Req::Shell { command },
        )]
    }

    /// Abort: asks first.
    pub fn abort_operation(&mut self) -> Vec<Out> {
        let Some(op) = self.open_operation().filter(|_| self.busy.is_none()) else {
            return Vec::new();
        };
        self.ask(
            format!("Abort the {op}? Your files go back to how they were before it, and what you resolved is lost."),
            Then::AbortOperation(op),
        )
    }

    // ---- remote -----------------------------------------------------------

    /// Fetch / Pull / Push (`runRemote`, page.tsx:547): Push and Pull ask.
    pub fn run_remote(&mut self, op: RemoteOp) -> Vec<Out> {
        let target = self
            .branch_label()
            .unwrap_or_else(|| "current branch".into());
        match op {
            RemoteOp::Push => {
                let ahead = self.data.as_ref().and_then(|d| d.ahead).unwrap_or(0.);
                let detail = if ahead > 0. {
                    format!(" ({} ahead)", commits(ahead))
                } else {
                    String::new()
                };
                let remote = match self.data.as_ref().and_then(|d| d.more.push_remote.as_ref()) {
                    Some(r) => format!("'{r}'"),
                    None => "remote".into(),
                };
                let then = match self.current_branch() {
                    Some(b) => Then::Push(b),
                    None => Then::Remote(op),
                };
                self.ask(format!("Push {target}{detail} to {remote}?"), then)
            }
            RemoteOp::Pull => self.ask(
                format!("Pull --ff-only into {target}? This aborts on non-fast-forward."),
                Then::Remote(op),
            ),
            RemoteOp::Fetch => self.remote_now(op),
        }
    }

    fn remote_now(&mut self, op: RemoteOp) -> Vec<Out> {
        self.busy = Some(Busy::of_remote(op));
        self.op_error = None;
        vec![self.send(Purpose::Remote(op), Req::Remote { op })]
    }

    /// The branch, when the status names one.
    fn current_branch(&self) -> Option<String> {
        let b = self.data.as_ref()?.branch.as_ref()?;
        (!b.is_empty()).then(|| b.clone())
    }

    /// A push of `branch`, or of the current one when it isn't known.
    fn push_now(&mut self, purpose: Purpose, branch: Option<String>) -> Vec<Out> {
        self.busy = Some(Busy::Push);
        self.op_error = None;
        let req = match branch {
            Some(branch) => Req::Push { branch },
            None => Req::Remote { op: RemoteOp::Push },
        };
        vec![self.send(purpose, req)]
    }

    /// Stop the commit that waits for its signing program (GF998).
    pub fn cancel_signing(&mut self) -> Vec<Out> {
        vec![self.send(Purpose::CancelSigning, Req::CancelSigning)]
    }

    /// "Pull + resolve" (`runPullWithClaude`, page.tsx:457).
    pub fn run_pull_with_claude(&mut self) -> Vec<Out> {
        if self.data.as_ref().is_some_and(|d| !d.files.is_empty()) {
            self.op_error = Some(PULL_REFUSED.into());
            return Vec::new();
        }
        let target = self
            .branch_label()
            .unwrap_or_else(|| "current branch".into());
        self.ask(
            format!("Pull and merge upstream into {target}? If conflicts arise, Claude Code will open in a new chat to resolve them."),
            Then::PullWithClaude,
        )
    }

    fn pull_merge_now(&mut self) -> Vec<Out> {
        self.busy = Some(Busy::Pull);
        self.op_error = None;
        vec![self.send(Purpose::PullMerge, Req::PullMerge)]
    }

    // ---- the commit box ---------------------------------------------------

    fn commit_busy(&self) -> bool {
        self.busy == Some(Busy::Commit)
    }

    /// Commit (⌘⏎).
    pub fn submit(&mut self) -> Vec<Out> {
        let busy = self.commit_busy();
        match self.commit_box.begin_submit(busy, self.checked.len()) {
            Some(message) => self.commit(message, self.checked.paths(), false),
            None => Vec::new(),
        }
    }

    /// `onCommit` (page.tsx:954) of the click whose ticked files are
    /// `paths`: with none it is refused, before any request (git would
    /// commit whatever is staged already).
    fn commit(&mut self, message: String, paths: Vec<String>, combo: bool) -> Vec<Out> {
        if paths.is_empty() {
            self.commit_failed(NO_FILES.into(), combo);
            return Vec::new();
        }
        self.busy = Some(Busy::Commit);
        vec![self.send(
            Purpose::Commit {
                combo,
                message: message.clone(),
            },
            Req::Commit {
                message,
                stage_paths: paths,
            },
        )]
    }

    /// `onCommit`'s `{ ok: false, error }` in the box; it ends the chain.
    fn commit_failed(&mut self, error: String, combo: bool) {
        self.commit_box.submitted("", Err(error));
        if combo {
            self.commit_box.end_combo();
        }
    }

    /// Generate.
    pub fn generate(&mut self) -> Vec<Out> {
        let busy = self.commit_busy();
        if !self.commit_box.begin_generate(busy, self.checked.len()) {
            return Vec::new();
        }
        self.generate_request(false)
    }

    /// `onGenerateMessage` (page.tsx:935) of this click.
    fn generate_request(&mut self, combo: bool) -> Vec<Out> {
        let paths = self.checked.paths();
        let purpose = Purpose::Generate {
            prefix: self.commit_prefix(),
            combo: combo.then(|| paths.clone()),
        };
        vec![self.send(purpose, Req::CommitMessage { paths })]
    }

    /// Commit & Push (⌘⇧⏎), or Stop while it runs.
    pub fn combo(&mut self) -> Vec<Out> {
        if self.commit_box.cancelling {
            return Vec::new();
        }
        if self.commit_box.combo_step.is_some() {
            self.commit_box.cancel_combo();
            return Vec::new();
        }
        let busy = self.commit_busy();
        match self.commit_box.begin_combo(busy, self.checked.len()) {
            Some(ComboStep::Generate) => self.generate_request(true),
            Some(_) => {
                let m = self.commit_box.message().to_owned();
                self.commit(m, self.checked.paths(), true)
            }
            None => Vec::new(),
        }
    }

    /// `runPushSilent` (page.tsx:415): no question, the error back to the
    /// caller.
    fn push_silent(&mut self, who: OpFor) -> Vec<Out> {
        let branch = self.current_branch();
        let error = self.op_error.take();
        let out = self.push_now(Purpose::PushFor(who), branch);
        self.op_error = error;
        out
    }

    // ---- branches ---------------------------------------------------------

    /// The chip: opens (loading the list) or closes the popover.
    pub fn toggle_branches(&mut self) -> Vec<Out> {
        if !self.branches.open && (self.busy.is_some() || self.branch_label().is_none()) {
            return Vec::new();
        }
        match self.branches.toggle() {
            Some(g) => vec![self.send(Purpose::Branches(g), Req::Branches)],
            None => Vec::new(),
        }
    }

    /// The popover's refresh button.
    pub fn reload_branches(&mut self) -> Vec<Out> {
        match self.branches.reload() {
            Some(g) => vec![self.send(Purpose::Branches(g), Req::Branches)],
            None => Vec::new(),
        }
    }

    /// A row pick or a submenu item.
    pub fn branch_action(&mut self, action: BranchAction) -> Vec<Out> {
        match &action {
            BranchAction::DeleteLocal(n) => {
                return self.ask(
                    crate::branches::delete_local_question(n),
                    Then::DeleteLocal(n.clone()),
                );
            }
            BranchAction::DeleteRemote(n) => {
                return self.ask(
                    crate::branches::delete_remote_question(n),
                    Then::DeleteRemote(n.clone()),
                );
            }
            _ => {}
        }
        match self.branches.start(&action) {
            Some(op) => self.branch_op(op),
            None => Vec::new(),
        }
    }

    /// The new-branch / rename prompt's answer (`None`: cancelled).
    pub fn answer_branch_prompt(&mut self, value: Option<&str>) -> Vec<Out> {
        match self.branches.answer_prompt(value) {
            Some(op) => self.branch_op(op),
            None => Vec::new(),
        }
    }

    /// The page's branch handlers (page.tsx:1037–1567): the busy guard,
    /// then the request.
    fn branch_op(&mut self, op: BranchOp) -> Vec<Out> {
        // The force delete is the first delete's own `onDeleteLocal`
        // (BranchSwitcher.tsx:303), whose `busy` was null: an op that began
        // since, such as the one a question before it confirmed, doesn't
        // refuse it.
        let guarded = !matches!(
            op,
            BranchOp::Compare { .. }
                | BranchOp::ShowDiff(_)
                | BranchOp::Update
                | BranchOp::Push
                | BranchOp::DeleteLocal { force: true, .. }
        );
        if guarded && let Some(b) = self.busy {
            let after = self.branches.op_done(Err(format!("busy: {}", b.as_str())));
            return self.after_branch_op(after);
        }
        let (busy, command, req) = match &op {
            BranchOp::Checkout(name) => (
                Some(Busy::Checkout),
                format!("git checkout {name}"),
                Req::Checkout {
                    name: name.clone(),
                    create: false,
                    start_point: None,
                },
            ),
            BranchOp::Create { name, start_point } => (
                Some(Busy::Checkout),
                format!("git checkout -b {name}"),
                Req::Checkout {
                    name: name.clone(),
                    create: true,
                    start_point: start_point.clone(),
                },
            ),
            BranchOp::Merge(name) => (
                Some(Busy::Merge),
                format!("git merge --no-edit {name}"),
                Req::Merge { name: name.clone() },
            ),
            BranchOp::RebaseCurrentOnto(onto) => (
                Some(Busy::Rebase),
                format!("git rebase {onto}"),
                Req::Rebase {
                    onto: onto.clone(),
                    checkout_branch: None,
                },
            ),
            BranchOp::CheckoutAndRebase { branch, onto } => (
                Some(Busy::Rebase),
                format!("git switch {branch} && git rebase {onto}"),
                Req::Rebase {
                    onto: onto.clone(),
                    checkout_branch: Some(branch.clone()),
                },
            ),
            BranchOp::Rename { old_name, new_name } => (
                Some(Busy::Rename),
                format!("git branch -m {old_name} {new_name}"),
                Req::Rename {
                    old_name: old_name.clone(),
                    new_name: new_name.clone(),
                },
            ),
            BranchOp::DeleteLocal { name, force } => (
                Some(Busy::DeleteBranch),
                format!("git branch {} {name}", if *force { "-D" } else { "-d" }),
                Req::Delete {
                    name: name.clone(),
                    target: DeleteTarget::Local { force: *force },
                },
            ),
            BranchOp::DeleteRemote(name) => (
                Some(Busy::DeleteBranch),
                remote_delete_command(name),
                Req::Delete {
                    name: name.clone(),
                    target: DeleteTarget::Remote,
                },
            ),
            BranchOp::Compare { base, head } => (
                None,
                format!("git log {base}..{head}"),
                Req::Compare {
                    base: base.clone(),
                    head: head.clone(),
                },
            ),
            BranchOp::ShowDiff(name) => (
                None,
                format!("git diff {name}"),
                Req::DiffWithWorktree { head: name.clone() },
            ),
            BranchOp::Update => {
                self.busy = Some(Busy::Pull);
                self.op_error = None;
                return vec![self.send(Purpose::UpdateFor, Req::Remote { op: RemoteOp::Pull })];
            }
            BranchOp::Push => return self.push_silent(OpFor::Branch),
        };
        if busy.is_some() {
            self.busy = busy;
            self.op_error = None;
        }
        vec![self.send(Purpose::Branch { op, command }, req)]
    }

    fn after_branch_op(&mut self, after: AfterOp) -> Vec<Out> {
        match after {
            AfterOp::Nothing => Vec::new(),
            AfterOp::Reload => self.reload_branches(),
            AfterOp::AskForce { name, error } => self.ask_after(
                crate::branches::force_delete_question(&name),
                Then::ForceDelete { name, error },
            ),
        }
    }

    /// A branch op's `OpResult` back to the popover.
    fn branch_result(&mut self, r: Result<(), String>) -> Vec<Out> {
        let after = self.branches.op_done(r);
        self.after_branch_op(after)
    }

    /// `handleConflictBody` (page.tsx:1178).
    fn conflicts(
        &mut self,
        rebase: bool,
        command: &str,
        target: &str,
        f: &MergeFailure,
    ) -> (Vec<Out>, String) {
        let conflicts = f.conflicts.clone().unwrap_or_default();
        self.console.push(
            command,
            ConsoleStatus::Error,
            &conflicts_output(&conflicts, f.output.as_deref()),
        );
        self.checked.clear();
        let mut out = Vec::new();
        self.deselect(&mut out);
        out.extend(self.refresh());
        let kind = if rebase { "rebase" } else { "merge" };
        let n = conflicts.len();
        if n > 0 {
            let from = if rebase {
                ConflictOf::Rebase(target.into())
            } else {
                ConflictOf::Merge(target.into())
            };
            out.extend(self.ask_after(
                format!(
                    "Open Claude Code to resolve {n} {kind} conflict{}?",
                    plural(n)
                ),
                Then::Resolve(Conflicts {
                    from,
                    paths: conflicts,
                }),
            ));
        }
        (out, format!("{n} conflict{} during {kind}", plural(n)))
    }

    // ---- the context menu (ChangeContextMenu) -----------------------------

    /// The open menu's items.
    pub fn menu_items(&self) -> Vec<MenuItem> {
        match &self.menu {
            Some(m) => menu::menu_items(&m.file, m.mode, self.mac, menu::reveal_label()),
            None => Vec::new(),
        }
    }

    /// The Git submenu's items.
    pub fn submenu_items(&self) -> Vec<MenuItem> {
        self.menu_items()
            .into_iter()
            .find_map(|it| match it {
                MenuItem::Submenu { items, .. } => Some(items),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// `onRowContextMenu`: the menu for the `mode` row of `path` at the
    /// pointer (`x`, `y`), kept inside the `vw` × `vh` window; the first
    /// item focused. A path not in the status opens nothing.
    pub fn open_menu(&mut self, path: &str, mode: DiffMode, x: f64, y: f64, vw: f64, vh: f64) {
        let Some(file) = self
            .data
            .as_ref()
            .and_then(|d| d.files.iter().find(|f| f.path == path))
            .cloned()
        else {
            return;
        };
        // `useState(clamp(… EST_WIDTH, EST_HEIGHT))`, then the layout
        // effect's clamp with the panel's real size.
        let (left, top) = menu::clamp(x, y, menu::EST_WIDTH, menu::EST_HEIGHT, vw, vh);
        self.menu = Some(MenuState {
            file,
            mode,
            x,
            y,
            left,
            top,
            focus: None,
            sub_open: false,
            sub_focus: None,
        });
        let items = self.menu_items();
        let (left, top) = menu::clamp(x, y, menu::EST_WIDTH, menu::panel_height(&items), vw, vh);
        let first = menu::focusable(&items).first().copied();
        if let Some(m) = self.menu.as_mut() {
            m.left = left;
            m.top = top;
            m.focus = first;
        }
    }

    /// `onClose` (a press outside, Escape, the window losing focus).
    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    /// The pointer over the panel's item `i` (`onMouseEnter`): an item
    /// closes the submenu and takes the focus (if enabled); the Git
    /// trigger opens the submenu without moving into it.
    pub fn menu_hover(&mut self, i: usize) {
        let items = self.menu_items();
        let Some(m) = self.menu.as_mut() else { return };
        match items.get(i) {
            Some(MenuItem::Submenu { .. }) => {
                m.sub_open = true;
                m.sub_focus = None;
                m.focus = Some(i);
            }
            Some(MenuItem::Item(e)) => {
                m.sub_open = false;
                m.sub_focus = None;
                if !e.disabled {
                    m.focus = Some(i);
                }
            }
            _ => {}
        }
    }

    /// The Git trigger clicked: the submenu opens with its first item
    /// focused.
    pub fn menu_open_sub(&mut self) {
        let sub = self.submenu_items();
        let first = menu::focusable(&sub).first().copied();
        if let Some(m) = self.menu.as_mut() {
            m.sub_open = true;
            m.sub_focus = first;
        }
    }

    /// A key in the menu (ChangeContextMenu.tsx:431).
    pub fn menu_key(&mut self, key: MenuKey) -> Vec<Out> {
        let items = self.menu_items();
        let sub = self.submenu_items();
        let Some(m) = self.menu.clone() else {
            return Vec::new();
        };
        let in_sub = m.sub_open && m.sub_focus.is_some();
        let (list, at) = if in_sub {
            (menu::focusable(&sub), m.sub_focus)
        } else {
            (menu::focusable(&items), m.focus)
        };
        let pos = at.and_then(|i| list.iter().position(|x| *x == i));
        let moved = match key {
            MenuKey::Up | MenuKey::Down => {
                menu::step_focus(list.len(), pos, key == MenuKey::Down).map(|p| list[p])
            }
            MenuKey::Home => list.first().copied(),
            MenuKey::End => list.last().copied(),
            MenuKey::Left => {
                if in_sub && let Some(menu) = self.menu.as_mut() {
                    menu.sub_open = false;
                    menu.sub_focus = None;
                }
                return Vec::new();
            }
            MenuKey::Right => {
                if !in_sub
                    && matches!(
                        at.and_then(|i| items.get(i)),
                        Some(MenuItem::Submenu { .. })
                    )
                {
                    self.menu_open_sub();
                }
                return Vec::new();
            }
            MenuKey::Enter => {
                let list_items = if in_sub { &sub } else { &items };
                return match at.and_then(|i| list_items.get(i)) {
                    Some(MenuItem::Item(e)) => self.menu_activate(&e.clone()),
                    Some(MenuItem::Submenu { .. }) => {
                        self.menu_open_sub();
                        Vec::new()
                    }
                    _ => Vec::new(),
                };
            }
        };
        if let (Some(i), Some(menu)) = (moved, self.menu.as_mut()) {
            if in_sub {
                menu.sub_focus = Some(i);
            } else {
                menu.focus = Some(i);
            }
        }
        Vec::new()
    }

    /// `activate(item)`: a disabled item does nothing; else the menu
    /// closes and the item runs.
    pub fn menu_activate(&mut self, entry: &menu::Entry) -> Vec<Out> {
        if entry.disabled {
            return Vec::new();
        }
        self.close_menu();
        self.menu_run(entry.action.clone())
    }

    /// The `ChangeMenuActions` (page.tsx:814) and the menu's own handlers.
    pub fn menu_run(&mut self, action: MenuAction) -> Vec<Out> {
        match action {
            MenuAction::CommitFile(path) => {
                self.checked.clear();
                self.checked.insert(&path);
                vec![Out::FocusCommit]
            }
            MenuAction::Rollback(path) => self.rollback_with_confirm(&path),
            MenuAction::ShowDiff(sel) => self.select_change(Some(sel)),
            MenuAction::OpenInWindow(sel) => vec![Out::OpenWindow(sel)],
            MenuAction::JumpToSource(path) => self.jump_to_source(&path),
            MenuAction::Remove(path) => self.remove_single(&path),
            MenuAction::Stage(path) => self.stage_single(StageOp::Stage, &path),
            MenuAction::Unstage(path) => self.stage_single(StageOp::Unstage, &path),
            MenuAction::CreatePatch(sel) => self.fetch_patch(sel, false),
            MenuAction::CopyPatch(sel) => self.fetch_patch(sel, true),
            MenuAction::Shelve(file) => {
                if self.refuse_submodule(&file.path) {
                    return Vec::new();
                }
                let q = menu::shelve_question(&file.path);
                self.ask(q, Then::Shelve(file))
            }
            MenuAction::CopyPath(path) => vec![Out::Clipboard(path)],
            MenuAction::Reveal(path) => {
                let Some(path) = self.inside_workspace(&path) else {
                    return Vec::new();
                };
                vec![self.send(Purpose::Reveal, Req::Reveal { path })]
            }
            MenuAction::Refresh => self.refresh(),
            MenuAction::ShowHistory(path) => {
                self.console.open = true;
                self.run_console_command(&menu::history_command(&path), false)
            }
        }
    }

    fn fetch_patch(&mut self, sel: DiffSelection, copy: bool) -> Vec<Out> {
        let req = Req::Diff {
            path: sel.path.clone(),
            mode: sel.mode,
        };
        vec![self.send(Purpose::Patch { sel, copy }, req)]
    }

    /// "Jump to Source" (page.tsx:807, the menu and F4): the Files page on
    /// the file, unless it's gone from disk.
    pub fn jump_to_source(&mut self, path: &str) -> Vec<Out> {
        let gone = self
            .data
            .as_ref()
            .and_then(|d| d.files.iter().find(|f| f.path == path))
            .is_some_and(|f| f.worktree == "D");
        if gone {
            return Vec::new();
        }
        match self.inside_workspace(path) {
            Some(path) => vec![Out::Navigate(menu::files_url(&self.scope.id, &path))],
            None => Vec::new(),
        }
    }

    /// A listed path as the Files page and Reveal take it, from the
    /// workspace's folder. That may be below the repository's top, where the
    /// list counts from (not TS, GF696): a file outside it is named in the
    /// banner instead of opening another one.
    fn inside_workspace(&mut self, path: &str) -> Option<String> {
        let Some(d) = &self.data else {
            return Some(path.to_owned());
        };
        let inside = d.more.inside_workspace(path).map(str::to_owned);
        if inside.is_none() {
            self.op_error = Some(format!(
                "{path} is outside this workspace's folder ({}), so it can't be opened here.",
                d.more.prefix.trim_end_matches('/')
            ));
        }
        inside
    }

    /// F4 on the page (page.tsx:865): Jump to Source for the selection.
    pub fn jump_key(&mut self) -> Vec<Out> {
        match self.selected.clone() {
            Some(s) => self.jump_to_source(&s.path),
            None => Vec::new(),
        }
    }

    /// Cmd/Ctrl+C on the selected change (`copyPath`, ChangesList.tsx:417):
    /// its path, and "Copied" on its row for 1.2 s.
    pub fn copy_key(&mut self) -> Vec<Out> {
        let Some(path) = self.selected.as_ref().map(|s| s.path.clone()) else {
            return Vec::new();
        };
        self.path_copies += 1;
        self.copied_path = Some((path.clone(), self.path_copies));
        vec![
            Out::Clipboard(path),
            Out::After {
                ms: 1200.,
                then: Later::PathCopiedOff(self.path_copies),
            },
        ]
    }

    /// Whether `path`'s row shows "Copied".
    pub fn just_copied(&self, path: &str) -> bool {
        self.copied_path.as_ref().is_some_and(|(p, _)| p == path)
    }

    /// ⌥⌘Z / Ctrl+Alt+Z on the page (page.tsx:874): Rollback… for the
    /// selection.
    pub fn rollback_key(&mut self) -> Vec<Out> {
        match self.selected.clone() {
            Some(s) => self.rollback_with_confirm(&s.path),
            None => Vec::new(),
        }
    }

    // ---- the console (GitConsole) ------------------------------------------

    /// `runConsoleCommand` (page.tsx:960): `raw` trimmed to the `shell`
    /// route; a `git <mutating subcommand>` refreshes the status after.
    /// `typed`: from the prompt (its history and input follow the run).
    pub fn run_console_command(&mut self, raw: &str, typed: bool) -> Vec<Out> {
        let command = js_trim(raw).to_owned();
        let mutates = mutates_git(&command);
        vec![self.send(
            Purpose::Console {
                command: command.clone(),
                mutates,
                typed,
            },
            Req::Shell { command },
        )]
    }

    /// The prompt's Enter / Run (`submitCommand`): gated by
    /// `promptDisabled` (`busy != null`).
    pub fn console_submit(&mut self) -> Vec<Out> {
        let disabled = self.busy.is_some();
        match self.console.prompt.begin(disabled) {
            Some(command) => self.run_console_command(&command, true),
            None => Vec::new(),
        }
    }

    /// The prompt's text changed (a keystroke).
    pub fn console_typed(&mut self, text: &str) {
        self.console.prompt.typed(text);
    }

    /// The copy button (`copyErrors`): the errors' transcript, then ✓ for
    /// 1.2 s.
    pub fn console_copy_errors(&mut self) -> Vec<Out> {
        match crate::console::copy_errors_text(&self.console.entries) {
            Some(text) => {
                self.console.copied_errors = true;
                vec![
                    Out::Clipboard(text),
                    Out::After {
                        ms: 1200.,
                        then: Later::CopiedOff,
                    },
                ]
            }
            None => Vec::new(),
        }
    }

    /// A delayed step came due.
    pub fn later(&mut self, then: Later) -> Vec<Out> {
        match then {
            Later::CopiedOff => self.console.copied_errors = false,
            Later::PathCopiedOff(n) => {
                self.copied_path.take_if(|(_, of)| *of == n);
            }
            Later::SavedFlashOff(g) => {
                if let Some(e) = self.editor.as_mut()
                    && e.flash_generation == g
                {
                    e.saved_flash = false;
                }
            }
        }
        Vec::new()
    }

    // ---- the file view (GitFileView) and its editor (FileEditor) -----------

    /// `canEdit` (GitFileView.tsx:123): the file is in the status and on
    /// disk.
    pub fn can_edit(&self) -> bool {
        self.selected_file().is_some_and(|f| f.worktree != "D")
    }

    /// The layout toggle (`setSplitMode`).
    pub fn set_split_mode(&mut self, split: bool) -> Vec<Out> {
        self.split_mode = split;
        let mut out = Vec::new();
        self.sync_editor(&mut out);
        out
    }

    /// The editor follows the selection: mounted for an editable file,
    /// reset on a new file, its old side reloaded on a new layout or base.
    fn sync_editor(&mut self, out: &mut Vec<Out>) {
        let mine = |s: &DiffSelection| self.unsaved_file() == Some(s.path.as_str());
        let want = match (&self.selected, self.can_edit()) {
            (Some(s), edit) if edit || mine(s) => Some((s.path.clone(), s.mode)),
            _ => None,
        };
        let Some((path, mode)) = want else {
            self.editor = None;
            return;
        };
        let split = self.split_mode;
        let (load_file, load_old) = match self.editor.as_mut() {
            None => {
                self.editor = Some(FileEditor::mount(&path, split, mode));
                (true, shows_split(split, mode))
            }
            Some(e) if e.path != path => {
                e.switch(&path, split, mode);
                (true, shows_split(split, mode))
            }
            Some(e) if e.split_key != (split, mode) => {
                e.resplit(split, mode);
                (false, shows_split(split, mode))
            }
            Some(_) => (false, false),
        };
        if load_file {
            self.editor_seq += 1;
            let g = self.editor_seq;
            if let Some(e) = self.editor.as_mut() {
                e.file_generation = g;
            }
            out.push(self.send(Purpose::File(g), Req::ReadFile { path: path.clone() }));
        }
        if load_old || load_file {
            self.editor_seq += 1;
            let g = self.editor_seq;
            if let Some(e) = self.editor.as_mut() {
                e.old_generation = g;
            }
            if load_old {
                out.push(self.send(
                    Purpose::Old(g),
                    Req::Show {
                        path,
                        rev: old_ref(mode).into(),
                    },
                ));
            }
        }
    }

    /// A keystroke in the editor.
    pub fn editor_edit(&mut self, text: &str) {
        if let Some(e) = self.editor.as_mut() {
            e.edit(text);
        }
    }

    /// Save (the button, ⌘S).
    pub fn editor_save(&mut self) -> Vec<Out> {
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        let path = e.path.clone();
        match e.begin_save() {
            Some(text) => vec![self.send(
                Purpose::Save {
                    path: path.clone(),
                    text: text.clone(),
                },
                Req::SaveFile { path, text },
            )],
            None => Vec::new(),
        }
    }

    /// Discard edits; a file that left the change list goes with them.
    pub fn editor_discard(&mut self) -> Vec<Out> {
        let left = self.editor_left();
        self.drop_edit();
        let mut out = Vec::new();
        if left {
            self.data_changed(&mut out);
        }
        out
    }

    fn drop_edit(&mut self) {
        if let Some(e) = self.editor.as_mut() {
            e.discard();
        }
    }

    // ---- answers ----------------------------------------------------------

    /// Request `ticket` answered.
    pub fn reply(&mut self, ticket: u64, reply: Reply) -> Vec<Out> {
        let mut outs = self.read_reply(ticket, reply);
        if !self.at_work()
            && let Some(q) = self.held.pop_front()
        {
            outs.extend(self.answered(q, true));
        }
        outs
    }

    fn read_reply(&mut self, ticket: u64, reply: Reply) -> Vec<Out> {
        let Some(purpose) = self.pending.remove(&ticket) else {
            return Vec::new();
        };
        match (purpose, reply) {
            (Purpose::Status(id), Reply::Status(r, took)) => self.status_answered(id, r, took),
            (Purpose::Pr(key), Reply::Pr(payload)) => {
                if key != self.pr_refresh_key {
                    return Vec::new();
                }
                if payload.failed {
                    // What an earlier answer said about this branch stays.
                    if self.pr_badge.is_none() && self.base_divergence.is_none() {
                        self.base_unknown = true;
                        self.default_base = payload.default_base;
                    }
                } else {
                    self.pr_badge = payload.badge;
                    self.base_divergence = payload.base;
                    self.base_unknown = false;
                    self.default_base = None;
                }
                Vec::new()
            }
            (Purpose::Draft, Reply::Text(r)) => {
                if let Ok(m) = r {
                    self.draft_message = m;
                    self.sync_commit_box();
                }
                Vec::new()
            }
            (Purpose::Diff(generation), Reply::Diff(r)) => {
                if generation == self.diff.generation {
                    match r {
                        Ok(p) => self.diff.answered(p),
                        Err(e) => self.diff.error = Some(e),
                    }
                    self.diff.loading = false;
                }
                Vec::new()
            }
            (Purpose::StageBulk { op, paths }, Reply::Done(r)) => {
                self.busy = None;
                match r {
                    Err(e) => {
                        self.console
                            .push(format!("git {}", op.as_str()), ConsoleStatus::Error, &e);
                        self.op_error = Some(e);
                        Vec::new()
                    }
                    Ok(()) => {
                        if op == StageOp::Discard {
                            let n = paths.len();
                            let list: Vec<String> =
                                paths.iter().map(|p| format!("  {p}")).collect();
                            self.console.push(
                                "git discard",
                                ConsoleStatus::Ok,
                                &format!(
                                    "Discarded changes in {n} file{}:\n{}",
                                    plural(n),
                                    list.join("\n")
                                ),
                            );
                        }
                        self.refresh()
                    }
                }
            }
            (Purpose::Revert(path), Reply::Done(r)) => {
                self.deleting_path = None;
                match r {
                    Err(e) => {
                        self.console
                            .push(format!("git discard {path}"), ConsoleStatus::Error, &e);
                        self.op_error = Some(e);
                        Vec::new()
                    }
                    Ok(()) => {
                        self.console.push(
                            "git discard",
                            ConsoleStatus::Ok,
                            &format!("Reverted: {path}"),
                        );
                        self.refresh()
                    }
                }
            }
            (Purpose::Remove { path, untracked }, Reply::Done(r)) => {
                self.deleting_path = None;
                match r {
                    Err(e) => {
                        self.console
                            .push(format!("git remove {path}"), ConsoleStatus::Error, &e);
                        self.op_error = Some(e);
                        Vec::new()
                    }
                    Ok(()) => {
                        let msg = if untracked {
                            format!("Deleted untracked file: {path}")
                        } else {
                            format!("git rm: {path}")
                        };
                        self.console.push("git remove", ConsoleStatus::Ok, &msg);
                        self.refresh()
                    }
                }
            }
            (Purpose::StageSingle { op, path }, Reply::Done(r)) => {
                self.busy = None;
                match r {
                    Err(e) => {
                        self.console.push(
                            format!("git {} {path}", op.as_str()),
                            ConsoleStatus::Error,
                            &e,
                        );
                        self.op_error = Some(e);
                        Vec::new()
                    }
                    Ok(()) => self.refresh(),
                }
            }
            (Purpose::Remote(op), Reply::Output(r)) => {
                self.busy = None;
                let command = format!("git {}", op.as_str());
                match r {
                    Err(e) => {
                        self.console.push(command, ConsoleStatus::Error, &e);
                        self.op_error = Some(e);
                        Vec::new()
                    }
                    Ok(o) => {
                        self.console.push(
                            command,
                            ConsoleStatus::Ok,
                            o.as_deref().unwrap_or_default(),
                        );
                        self.refresh()
                    }
                }
            }
            (Purpose::CancelSigning, Reply::Done(r)) => {
                if let Err(e) = r {
                    self.op_error = Some(e);
                }
                self.refresh()
            }
            (Purpose::PushFor(who), Reply::Output(r)) => {
                self.busy = None;
                let (mut out, result) = match r {
                    Err(e) => {
                        self.console.push("git push", ConsoleStatus::Error, &e);
                        (Vec::new(), Err(summarize_git_error(&e)))
                    }
                    Ok(o) => {
                        self.console.push(
                            "git push",
                            ConsoleStatus::Ok,
                            o.as_deref().unwrap_or_default(),
                        );
                        (self.refresh(), Ok(()))
                    }
                };
                match who {
                    OpFor::Combo => {
                        if let Err(e) = result {
                            self.commit_box.error =
                                Some(format!("Committed locally; push failed: {e}"));
                        }
                        self.commit_box.end_combo();
                    }
                    OpFor::Branch => out.extend(self.branch_result(result)),
                }
                out
            }
            (Purpose::UpdateFor, Reply::Output(r)) => {
                self.busy = None;
                let command = "git pull --ff-only";
                let (mut out, result) = match r {
                    Err(e) => {
                        self.console.push(command, ConsoleStatus::Error, &e);
                        (Vec::new(), Err(summarize_git_error(&e)))
                    }
                    Ok(o) => {
                        self.console.push(
                            command,
                            ConsoleStatus::Ok,
                            o.as_deref().unwrap_or_default(),
                        );
                        (self.refresh(), Ok(()))
                    }
                };
                out.extend(self.branch_result(result));
                out
            }
            (Purpose::PullMerge, Reply::Merge(r)) => {
                self.busy = None;
                let command = "git pull (merge)";
                match r {
                    Ok(o) => {
                        self.console.push(
                            command,
                            ConsoleStatus::Ok,
                            o.as_deref().unwrap_or_default(),
                        );
                        self.refresh()
                    }
                    Err(f) if f.conflicts.as_ref().is_some_and(|c| !c.is_empty()) => {
                        let conflicts = f.conflicts.clone().unwrap_or_default();
                        self.console.push(
                            command,
                            ConsoleStatus::Error,
                            &conflicts_output(&conflicts, f.output.as_deref()),
                        );
                        let mut out = self.refresh();
                        let n = conflicts.len();
                        out.extend(self.ask_after(
                            format!("Open Claude Code to resolve {n} conflict{}?", plural(n)),
                            Then::Resolve(Conflicts {
                                from: ConflictOf::Pull,
                                paths: conflicts,
                            }),
                        ));
                        out
                    }
                    Err(f) => {
                        self.console.push(
                            command,
                            ConsoleStatus::Error,
                            &with_output(&f.message, f.output.as_deref()),
                        );
                        self.op_error = Some(f.message);
                        // It may have stopped with the merge open (GF996).
                        self.refresh()
                    }
                }
            }
            (Purpose::Generate { prefix, combo }, Reply::Text(r)) => {
                if let Some(paths) = combo {
                    if self.commit_box.cancelled() {
                        self.commit_box.end_combo();
                        return Vec::new();
                    }
                    match r {
                        Err(e) => {
                            self.commit_box.error = Some(e);
                            self.commit_box.end_combo();
                            Vec::new()
                        }
                        Ok(m) => {
                            let next = CommitBox::with_prefix(&m, prefix.as_deref());
                            self.commit_box.combo_generated(next.clone());
                            vec![self.send(
                                Purpose::SaveDraft {
                                    message: next.clone(),
                                    then: AfterSave::Combo(paths),
                                },
                                Req::SaveDraft { message: next },
                            )]
                        }
                    }
                } else {
                    match self.commit_box.generated(r, prefix.as_deref()) {
                        Some(next) => vec![self.send(
                            Purpose::SaveDraft {
                                message: next.clone(),
                                then: AfterSave::Generate,
                            },
                            Req::SaveDraft { message: next },
                        )],
                        None => Vec::new(),
                    }
                }
            }
            (Purpose::SaveDraft { message, then }, Reply::Done(r)) => {
                if r.is_ok() {
                    self.draft_message = message.clone();
                    self.sync_commit_box();
                }
                match then {
                    AfterSave::Generate => {
                        self.commit_box.generate_done();
                        Vec::new()
                    }
                    AfterSave::Combo(paths) => {
                        if self.commit_box.cancelled() {
                            self.commit_box.end_combo();
                            return Vec::new();
                        }
                        self.commit_box.combo_step = Some(ComboStep::Commit);
                        // The generated message, not the box's text now
                        // (`onCommit(messageToCommit)`).
                        self.commit(message, paths, true)
                    }
                }
            }
            (Purpose::Commit { combo, message }, Reply::Commit(r)) => {
                self.busy = None;
                let result = match r {
                    Err(e) => {
                        self.console.push("git commit", ConsoleStatus::Error, &e);
                        Err(summarize_git_error(&e))
                    }
                    Ok(c) => {
                        let sha = js_slice_to(c.sha.as_deref().unwrap_or_default(), 7);
                        let subject = c.subject.as_deref().unwrap_or_default();
                        let line = if sha.is_empty() {
                            subject.to_owned()
                        } else {
                            format!("[{sha}] {subject}")
                        };
                        self.console.push("git commit", ConsoleStatus::Ok, &line);
                        Ok(())
                    }
                };
                let mut out = Vec::new();
                if result.is_ok() {
                    self.checked.clear();
                    self.deselect(&mut out);
                    out.extend(self.refresh());
                }
                match (combo, result) {
                    (false, r) => {
                        let ok = r.is_ok();
                        self.commit_box.submitted(&message, r);
                        if ok {
                            out.push(self.send(
                                Purpose::ClearDraft {
                                    then: AfterClear::Submit,
                                },
                                Req::ClearDraft,
                            ));
                        }
                    }
                    (true, Err(e)) => self.commit_failed(e, true),
                    (true, Ok(())) => {
                        self.commit_box.committed(&message);
                        out.push(self.send(
                            Purpose::ClearDraft {
                                then: AfterClear::Combo,
                            },
                            Req::ClearDraft,
                        ));
                    }
                }
                out
            }
            (Purpose::ClearDraft { then }, Reply::Done(r)) => {
                if r.is_ok() {
                    self.draft_message.clear();
                    self.sync_commit_box();
                }
                match then {
                    AfterClear::Submit => Vec::new(),
                    AfterClear::Combo => {
                        if self.commit_box.cancelled() {
                            self.commit_box.end_combo();
                            return Vec::new();
                        }
                        self.commit_box.combo_step = Some(ComboStep::Push);
                        self.push_silent(OpFor::Combo)
                    }
                }
            }
            (Purpose::Branches(g), Reply::Branches(r)) => {
                self.branches.loaded(g, r);
                Vec::new()
            }
            (Purpose::Branch { op, command }, Reply::Done(r)) => {
                // checkout / create: no `j.output` read.
                self.busy = None;
                match r {
                    Err(e) => {
                        self.console.push(command, ConsoleStatus::Error, &e);
                        self.branch_result(Err(summarize_git_error(&e)))
                    }
                    Ok(()) => {
                        let line = match &op {
                            BranchOp::Create {
                                name,
                                start_point: Some(sp),
                            } => format!("Created and switched to '{name}' from '{sp}'"),
                            BranchOp::Create { name, .. } => {
                                format!("Created and switched to '{name}'")
                            }
                            BranchOp::Checkout(name) => format!("Switched to branch '{name}'"),
                            _ => String::new(),
                        };
                        self.console.push(command, ConsoleStatus::Ok, &line);
                        self.checked.clear();
                        let mut out = Vec::new();
                        self.deselect(&mut out);
                        out.extend(self.refresh());
                        out.extend(self.branch_result(Ok(())));
                        out
                    }
                }
            }
            (Purpose::Branch { op, command }, Reply::Output(r)) => {
                self.branch_output(op, command, r)
            }
            (Purpose::File(g), Reply::File(r)) => {
                if let Some(e) = self.editor.as_mut()
                    && e.file_generation == g
                {
                    e.loaded(r);
                }
                Vec::new()
            }
            (Purpose::Old(g), Reply::Text(r)) => {
                if let Some(e) = self.editor.as_mut()
                    && e.old_generation == g
                {
                    e.old_loaded(r);
                }
                Vec::new()
            }
            (Purpose::Save { path, text }, Reply::Done(r)) => {
                // Another file's editor has its own text.
                let Some(e) = self.editor.as_mut().filter(|e| e.path == path) else {
                    if let Err(e) = r {
                        self.op_error = Some(format!("{path}: {e}"));
                    }
                    return Vec::new();
                };
                if !e.saved(text, r) {
                    return Vec::new();
                }
                let g = e.flash_generation;
                let mut out = vec![Out::After {
                    ms: 1200.,
                    then: Later::SavedFlashOff(g),
                }];
                // `onSaved`: the status follows the new working tree.
                out.extend(self.refresh());
                out
            }
            (
                Purpose::Console {
                    command,
                    mutates,
                    typed,
                },
                Reply::Shell(r),
            ) => {
                match r {
                    Ok(j) => {
                        let (status, output) = shell_entry(&j);
                        self.console.push(command.clone(), status, &output);
                    }
                    Err(e) => self.console.push(command.clone(), ConsoleStatus::Error, &e),
                }
                if typed {
                    self.console.prompt.finished(&command);
                }
                if mutates { self.refresh() } else { Vec::new() }
            }
            (Purpose::Patch { sel, copy }, Reply::Diff(r)) => {
                let text = r.and_then(|p| menu::patch_text(&sel.path, sel.mode, &p));
                match text {
                    Err(e) => {
                        self.op_error = Some(e);
                        Vec::new()
                    }
                    Ok(text) if copy => {
                        self.console.push(
                            "copy patch",
                            ConsoleStatus::Info,
                            &menu::copy_patch_info(&sel.path, sel.mode),
                        );
                        vec![Out::Clipboard(text)]
                    }
                    Ok(text) => vec![Out::SavePatch {
                        file_name: format!("{}.patch", menu::patch_leaf(&sel.path)),
                        text,
                        done: menu::create_patch_info(&sel.path, sel.mode),
                    }],
                }
            }
            (Purpose::Reveal, Reply::Done(r)) => {
                if let Err(e) = r {
                    self.op_error = Some(e);
                }
                Vec::new()
            }
            (Purpose::Branch { op, command }, Reply::Merge(r)) => {
                self.busy = None;
                let rebase = !matches!(op, BranchOp::Merge(_));
                match r {
                    Ok(o) => {
                        self.console.push(
                            &command,
                            ConsoleStatus::Ok,
                            o.as_deref().unwrap_or_default(),
                        );
                        let mut out = Vec::new();
                        if rebase {
                            self.checked.clear();
                            self.deselect(&mut out);
                        }
                        out.extend(self.refresh());
                        out.extend(self.branch_result(Ok(())));
                        out
                    }
                    Err(f) if f.conflicts.is_some() => {
                        let target = match &op {
                            BranchOp::Merge(n) => n.clone(),
                            BranchOp::CheckoutAndRebase { branch, onto } => {
                                format!("{branch} onto {onto}")
                            }
                            BranchOp::RebaseCurrentOnto(onto) => format!("current onto {onto}"),
                            _ => String::new(),
                        };
                        let (mut out, error) = self.conflicts(rebase, &command, &target, &f);
                        // The popover hears the error after the question.
                        out.extend(self.branch_result(Err(error)));
                        out
                    }
                    Err(f) => {
                        self.console.push(
                            &command,
                            ConsoleStatus::Error,
                            &with_output(&f.message, f.output.as_deref()),
                        );
                        // It may have stopped with the merge or rebase open
                        // (GF996), or after the switch.
                        let mut out = self.refresh();
                        out.extend(self.branch_result(Err(summarize_git_error(&f.message))));
                        out
                    }
                }
            }
            _ => Vec::new(),
        }
    }

    /// rename / delete / compare / diff: the `output` answers.
    fn branch_output(
        &mut self,
        op: BranchOp,
        command: String,
        r: Result<Option<String>, String>,
    ) -> Vec<Out> {
        let read_only = matches!(op, BranchOp::Compare { .. } | BranchOp::ShowDiff(_));
        if !read_only {
            self.busy = None;
        }
        match r {
            Err(e) => {
                self.console.push(&command, ConsoleStatus::Error, &e);
                // The local delete hands back the full text (the popover
                // looks for "not fully merged" in it).
                let shown = if matches!(op, BranchOp::DeleteLocal { .. }) {
                    e
                } else {
                    summarize_git_error(&e)
                };
                self.branch_result(Err(shown))
            }
            Ok(o) => {
                let fallback = match &op {
                    BranchOp::Rename { old_name, new_name } => {
                        format!("Renamed '{old_name}' → '{new_name}'")
                    }
                    BranchOp::DeleteLocal { name, .. } => format!("Deleted '{name}'"),
                    BranchOp::DeleteRemote(name) => format!("Deleted remote '{name}'"),
                    _ => String::new(),
                };
                self.console
                    .push(&command, ConsoleStatus::Ok, &o.unwrap_or(fallback));
                let mut out = Vec::new();
                if read_only {
                    self.console.open = true;
                } else {
                    out.extend(self.refresh());
                }
                out.extend(self.branch_result(Ok(())));
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `onCommit` and the chain with no file (page.tsx:957): the TS's error
    /// in the box, no request, nothing busy, the chain over. The buttons
    /// refuse the click first, so only the handler itself shows it.
    #[test]
    fn a_commit_of_no_files_is_refused() {
        let (mut p, _) = GitPage::new(Scope {
            id: "wks_1".into(),
            name: "demo".into(),
            root_path: "/tmp/demo".into(),
            commit_prefix: None,
        });
        for combo in [false, true] {
            p.commit_box.error = None;
            p.commit_box.combo_step = combo.then_some(ComboStep::Commit);
            assert!(p.commit("m".into(), Vec::new(), combo).is_empty());
            assert_eq!(
                p.commit_box.error.as_deref(),
                Some("select at least one file")
            );
            assert_eq!(p.busy, None);
            assert_eq!(p.commit_box.combo_step, None);
            assert!(p.console.entries.is_empty());
        }
    }
}
