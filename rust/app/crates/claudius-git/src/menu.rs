//! `components/git/ChangeContextMenu.tsx`: a change row's right-click menu.
//! Its items and their disabled rules ([`menu_items`]), the placement
//! ([`clamp`]), the keyboard walk ([`step_focus`]), the patch it exports
//! ([`patch_text`], [`patch_leaf`]) and the console commands the page builds
//! for it (`shelve`, `showHistory`, page.tsx:829-848, with `shQuote`).

use crate::changes::{DiffMode, DiffSelection};
use crate::types::{DiffPayload, GitFileChange};

/// `EST_WIDTH` / `EST_HEIGHT` (ChangeContextMenu.tsx:85): the first
/// placement, before the panel is measured.
pub const EST_WIDTH: f64 = 288.;
pub const EST_HEIGHT: f64 = 440.;

/// What an item does (the `ChangeMenuActions` it calls, or the menu's own
/// patch / clipboard / reveal handlers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    CommitFile(String),
    Rollback(String),
    ShowDiff(DiffSelection),
    OpenInWindow(DiffSelection),
    JumpToSource(String),
    Remove(String),
    Stage(String),
    Unstage(String),
    CreatePatch(DiffSelection),
    CopyPatch(DiffSelection),
    Shelve(GitFileChange),
    CopyPath(String),
    Reveal(String),
    Refresh,
    ShowHistory(String),
}

/// `MenuItem` (ChangeContextMenu.tsx:65).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Item(Entry),
    Separator,
    Submenu {
        label: &'static str,
        icon: &'static str,
        test_id: &'static str,
        items: Vec<MenuItem>,
    },
}

/// An actionable row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub label: &'static str,
    pub icon: &'static str,
    pub shortcut: Option<&'static str>,
    pub disabled: bool,
    pub title: Option<&'static str>,
    pub test_id: &'static str,
    pub action: MenuAction,
}

fn item(
    label: &'static str,
    icon: &'static str,
    test_id: &'static str,
    action: MenuAction,
) -> Entry {
    Entry {
        label,
        icon,
        shortcut: None,
        disabled: false,
        title: None,
        test_id,
        action,
    }
}

impl Entry {
    fn key(mut self, shortcut: &'static str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }
    fn off(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    fn titled(mut self, title: Option<&'static str>) -> Self {
        self.title = title;
        self
    }
}

/// The three flags the items read (ChangeContextMenu.tsx:122-125).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flags {
    /// `mode === "untracked"` (the row's group, not the file's flag).
    pub untracked: bool,
    pub has_staged: bool,
    pub has_unstaged: bool,
    /// `file.worktree !== "D"`.
    pub on_disk: bool,
}

/// The flags of `file` in the `mode` row.
pub fn flags(file: &GitFileChange, mode: DiffMode) -> Flags {
    Flags {
        untracked: mode == DiffMode::Untracked,
        has_staged: !file.untracked && file.index != " " && file.index != "?",
        has_unstaged: file.untracked || (file.worktree != " " && file.worktree != "?"),
        on_disk: file.worktree != "D",
    }
}

/// The menu's items (ChangeContextMenu.tsx:199-342) for `file` in the
/// `mode` row; `mac` picks the shortcut hints and `reveal` is
/// `revealLabel()`.
pub fn menu_items(
    file: &GitFileChange,
    mode: DiffMode,
    mac: bool,
    reveal: &'static str,
) -> Vec<MenuItem> {
    let f = flags(file, mode);
    let path = file.path.clone();
    let sel = DiffSelection::new(&path, mode);
    let p = || path.clone();
    use MenuAction as A;
    use MenuItem::{Item, Separator};
    vec![
        Item(item(
            "Commit File…",
            "GitCommitHorizontal",
            "change-menu-commit",
            A::CommitFile(p()),
        )),
        Item(
            item(
                "Rollback…",
                "Undo2",
                "change-menu-rollback",
                A::Rollback(p()),
            )
            .key(if mac { "⌥⌘Z" } else { "Ctrl+Alt+Z" })
            .off(f.untracked)
            .titled(
                f.untracked
                    .then_some("Unversioned files have no HEAD version — use Delete"),
            ),
        ),
        Item(item(
            "Show Diff",
            "FileDiff",
            "change-menu-show-diff",
            A::ShowDiff(sel.clone()),
        )),
        Item(item(
            "Show Diff in New Window",
            "ExternalLink",
            "change-menu-new-window",
            A::OpenInWindow(sel.clone()),
        )),
        Item(
            item(
                "Jump to Source",
                "Pencil",
                "change-menu-jump",
                A::JumpToSource(p()),
            )
            .key("F4")
            .off(!f.on_disk)
            .titled((!f.on_disk).then_some("Deleted from disk")),
        ),
        Separator,
        Item(
            item("Delete…", "Trash2", "change-menu-delete", A::Remove(p())).key(if mac {
                "⌫"
            } else {
                "Del"
            }),
        ),
        Item(
            item("Add to VCS", "Plus", "change-menu-add", A::Stage(p()))
                .off(!f.untracked)
                .titled(Some(if f.untracked {
                    "git add"
                } else {
                    "Already under version control"
                })),
        ),
        Separator,
        Item(item(
            "Create Patch from Local Changes…",
            "FileDown",
            "change-menu-create-patch",
            A::CreatePatch(sel.clone()),
        )),
        Item(item(
            "Copy as Patch to Clipboard",
            "ClipboardCopy",
            "change-menu-copy-patch",
            A::CopyPatch(sel),
        )),
        Item(
            item(
                "Shelve Changes…",
                "Archive",
                "change-menu-shelve",
                A::Shelve(file.clone()),
            )
            .titled(Some("git stash push -- <file>")),
        ),
        Separator,
        Item(
            item(
                "Copy Path",
                "Copy",
                "change-menu-copy-path",
                A::CopyPath(p()),
            )
            .key(if mac { "⌘C" } else { "Ctrl+C" }),
        ),
        Item(item(
            reveal,
            "FolderOpen",
            "change-menu-reveal",
            A::Reveal(p()),
        )),
        Item(item(
            "Refresh",
            "RefreshCw",
            "change-menu-refresh",
            A::Refresh,
        )),
        Separator,
        MenuItem::Submenu {
            label: "Git",
            icon: "GitBranch",
            test_id: "change-menu-git",
            items: vec![
                Item(
                    item("Add", "Plus", "change-menu-git-add", A::Stage(p()))
                        .off(!f.has_unstaged)
                        .titled(Some(if f.has_unstaged {
                            "git add — stage this file"
                        } else {
                            "Nothing unstaged"
                        })),
                ),
                Item(
                    item(
                        "Unstage",
                        "Minus",
                        "change-menu-git-unstage",
                        A::Unstage(p()),
                    )
                    .off(!f.has_staged)
                    .titled(Some(if f.has_staged {
                        "git restore --staged"
                    } else {
                        "Nothing staged"
                    })),
                ),
                Separator,
                Item(
                    item(
                        "Show History",
                        "History",
                        "change-menu-git-history",
                        A::ShowHistory(p()),
                    )
                    .off(f.untracked)
                    .titled(Some(if f.untracked {
                        "Unversioned — no history yet"
                    } else {
                        "git log --follow, in the console"
                    })),
                ),
            ],
        },
    ]
}

/// A panel's drawn height (`w-72 … py-1 border`): 2 px of border, 8 of
/// padding, 24 a row (`py-1`, a 16 px line) and 9 a separator (`my-1
/// h-px`). The TS clamps again with the measured rect after its first
/// paint; the rows here are fixed, so their sum is that rect.
pub fn panel_height(items: &[MenuItem]) -> f64 {
    10. + items
        .iter()
        .map(|it| match it {
            MenuItem::Separator => 9.,
            _ => 24.,
        })
        .sum::<f64>()
}

/// Where the submenu's panel sits (Submenu, ChangeContextMenu.tsx:559):
/// beside its trigger row (`left-full`, `-mt-1`), flipped left of it
/// (`right-full`) when it would run past `vw - 8`, shifted up to end at
/// `vh - 8`. `left` / `top` are the main panel's, `trigger_top` the
/// trigger row's offset in it.
pub fn submenu_origin(
    left: f64,
    top: f64,
    trigger_top: f64,
    sub_height: f64,
    vw: f64,
    vh: f64,
) -> (f64, f64) {
    // The trigger's wrapper starts inside the 1 px border.
    let (inner_left, inner_right) = (left + 1., left + EST_WIDTH - 1.);
    let y = top + trigger_top - 4.;
    let right_if_unflipped = inner_right + EST_WIDTH;
    let x = if right_if_unflipped > vw - 8. {
        inner_left - EST_WIDTH
    } else {
        inner_right
    };
    let shift_up = (y + sub_height - (vh - 8.)).max(0.);
    (x, y - shift_up)
}

/// The top of item `i` in its panel (inside the border and the padding).
pub fn row_top(items: &[MenuItem], i: usize) -> f64 {
    1. + 4. + panel_height(&items[..i.min(items.len())]) - 10.
}

/// `focusableItems`: the indexes (into `items`) the keyboard walks, the
/// enabled items and the submenu's trigger, in order.
pub fn focusable(items: &[MenuItem]) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, it)| match it {
            MenuItem::Item(e) => !e.disabled,
            MenuItem::Submenu { .. } => true,
            MenuItem::Separator => false,
        })
        .map(|(i, _)| i)
        .collect()
}

/// ↑ / ↓ (ChangeContextMenu.tsx:443): from `idx` (`None`: nothing focused,
/// ↓ lands on the first, ↑ on the last), wrapping.
pub fn step_focus(len: usize, idx: Option<usize>, down: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match idx {
        None if down => 0,
        None => len - 1,
        Some(i) if down => (i + 1) % len,
        Some(i) => (i + len - 1) % len,
    })
}

/// `Math.round`: halves toward +∞.
fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1. } else { f }
}

/// `clamp` (ChangeContextMenu.tsx:610): the menu kept 8 px inside the
/// `vw` × `vh` viewport, `(left, top)`.
pub fn clamp(x: f64, y: f64, width: f64, height: f64, vw: f64, vh: f64) -> (f64, f64) {
    let left = 8f64.max(x.min(vw - width - 8.));
    let top = 8f64.max(y.min(vh - height - 8.));
    (js_round(left), js_round(top))
}

/// `modeLabel` (ChangeContextMenu.tsx:606).
pub fn mode_label(mode: DiffMode) -> &'static str {
    match mode {
        DiffMode::Staged => "staged",
        DiffMode::Untracked => "new-file",
        DiffMode::Worktree => "unstaged",
    }
}

/// `fetchPatch`'s read of an ok diff (ChangeContextMenu.tsx:139-141): a
/// binary file or an empty diff is an error, the text ends with `\n`.
pub fn patch_text(path: &str, mode: DiffMode, payload: &DiffPayload) -> Result<String, String> {
    if payload.binary {
        return Err(format!("{path} is binary — no text patch to export"));
    }
    if payload.diff.is_empty() {
        return Err(format!("No {} changes in {path}", mode_label(mode)));
    }
    Ok(if payload.diff.ends_with('\n') {
        payload.diff.clone()
    } else {
        format!("{}\n", payload.diff)
    })
}

/// `path.replace(/\/+$/, "").split("/").pop() || "changes"`.
pub fn patch_leaf(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit('/').next() {
        Some(leaf) if !leaf.is_empty() => leaf,
        _ => "changes",
    }
}

/// The console line `createPatch` logs (ChangeContextMenu.tsx:161).
pub fn create_patch_info(path: &str, mode: DiffMode) -> String {
    format!(
        "Saved {}.patch ({} changes in {path})",
        patch_leaf(path),
        mode_label(mode)
    )
}

/// The console line `copyPatch` logs (ChangeContextMenu.tsx:169).
pub fn copy_patch_info(path: &str, mode: DiffMode) -> String {
    format!("Copied {} changes in {path} as a patch", mode_label(mode))
}

/// `shQuote` (page.tsx:105): POSIX single quotes.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The shelve question (page.tsx:831).
pub fn shelve_question(path: &str) -> String {
    format!("Shelve {path}? Its changes move to a git stash (restore with `git stash pop`).")
}

/// The shelve command (page.tsx:838): untracked files need
/// `--include-untracked` or stash ignores the pathspec.
///
/// Not TS:
/// * each path is a literal one from the repository's top ([`top_path`]);
/// * a rename is unstaged first and both its names are stashed (GF1047).
///   With the new name alone, neither file is left on disk and the old one
///   stays staged as deleted.
pub fn shelve_command(file: &GitFileChange) -> String {
    let message = sh_quote(&format!("Shelved {}", file.path));
    if (file.index == "R" || file.worktree == "R")
        && let Some(old) = &file.old_path
    {
        let both = format!("{} {}", top_path(old), top_path(&file.path));
        return format!(
            "git reset -q -- {both} && git stash push --include-untracked -m {message} -- {both}"
        );
    }
    let flags = if file.untracked {
        "--include-untracked "
    } else {
        ""
    };
    format!(
        "git stash push {flags}-m {message} -- {}",
        top_path(&file.path)
    )
}

/// A listed path for the console, quoted. The list counts from the
/// repository's top while the console runs in the workspace's folder, which
/// may be below it (GF696), and git reads `a[1].txt` as a pattern (GF1118).
fn top_path(path: &str) -> String {
    sh_quote(&format!(":(top,literal){path}"))
}

/// Show History's command (page.tsx:846).
pub fn history_command(path: &str) -> String {
    format!(
        "git log --follow -n 200 --date=short --format='%h  %ad  %<(18,trunc)%an  %s' -- {}",
        top_path(path)
    )
}

/// Jump to Source's URL (page.tsx:811).
pub fn files_url(ws: &str, path: &str) -> String {
    format!(
        "/{ws}/files?path={}",
        crate::data::encode_uri_component(path)
    )
}

/// `revealLabel()` (FilePathContextMenu.tsx) for the OS the app runs on.
pub fn reveal_label() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Show in Explorer",
        "macos" => "Reveal in Finder",
        _ => "Open Containing Folder",
    }
}
