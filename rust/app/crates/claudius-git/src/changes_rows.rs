//! The changes list as rows, one after the other (GF881): what each is and
//! how high. Made once for a status and the folds, not in each draw.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use claudius_a11y::{LongList, Rows};
use gpui_kit::{Pixels, SharedString, px};

use crate::changes::{self, DiffMode, DirNode, GROUPS, GroupKey};
use crate::page::{Checked, GitPage};
use crate::types::GitFileChange;

/// A group's `py-1` and its 14 px line.
const GROUP_PX: f32 = 22.;
/// A folder's or a file's `py-0.5` and its 16 px line.
pub(crate) const ROW_PX: f32 = 20.;
/// The line under each group.
const LINE_PX: f32 = 1.;

pub(crate) enum What {
    Group {
        key: GroupKey,
        title: &'static str,
        count: usize,
    },
    Dir {
        name: String,
        path: String,
        /// Every file at or below it.
        files: Rc<Vec<String>>,
        mode: DiffMode,
        depth: usize,
    },
    File {
        file: GitFileChange,
        mode: DiffMode,
        depth: usize,
    },
}

pub(crate) struct Row {
    pub what: What,
    /// The last of its group, with the line under it.
    pub last: bool,
}

/// What the rows are made from.
#[derive(PartialEq)]
struct Of {
    mount: u64,
    data: u64,
    by_directory: bool,
    groups: HashSet<GroupKey>,
    dirs: BTreeSet<String>,
}

pub(crate) struct ChangeRows {
    of: Of,
    pub rows: Vec<Row>,
    pub table: Rc<Rows>,
    /// How many files there are, folded or not.
    pub files: usize,
    /// Every file's path, for the header's checkbox.
    paths: Vec<String>,
    ticks: RefCell<Ticks>,
}

/// The checkboxes of more than one file, for one set of ticked files.
#[derive(Default)]
struct Ticks {
    /// [`Checked::revision`].
    revision: Option<u64>,
    all: Option<bool>,
    dirs: HashMap<usize, Option<bool>>,
}

/// The name of a file's row in the list.
pub(crate) fn file_key(path: &str, mode: DiffMode) -> String {
    format!("file-{}-{path}", mode.as_str())
}

impl ChangeRows {
    fn new(p: &GitPage, of: Of) -> Self {
        let mut groups = p.groups();
        let paths: Vec<String> = groups.visible().map(|f| f.path.clone()).collect();
        let mut rows = Vec::new();
        for (key, mode, title) in GROUPS {
            let files = groups.take(key);
            if files.is_empty() {
                continue;
            }
            rows.push(What::Group {
                key,
                title,
                count: files.len(),
            });
            if !p.collapsed_groups.contains(&key) {
                if p.group_by_directory {
                    push_dir(
                        &mut rows,
                        changes::build_dir_tree(&files),
                        mode,
                        0,
                        &p.collapsed_dirs,
                    );
                } else {
                    rows.extend(files.into_iter().map(|file| What::File {
                        file,
                        mode,
                        depth: 0,
                    }));
                }
            }
        }
        let starts = |r: Option<&What>| matches!(r, None | Some(What::Group { .. }));
        let last: Vec<bool> = (1..=rows.len()).map(|i| starts(rows.get(i))).collect();
        let rows: Vec<Row> = rows
            .into_iter()
            .zip(last)
            .map(|(what, last)| Row { what, last })
            .collect();
        ChangeRows {
            of,
            table: Rc::new(Rows::new(rows.iter().map(Row::place)).held()),
            files: paths.len(),
            rows,
            paths,
            ticks: RefCell::default(),
        }
    }

    /// The header's checkbox ([`GitPage::all_checked`]).
    pub fn all_checked(&self, checked: &Checked) -> Option<bool> {
        let mut ticks = self.ticks(checked);
        if ticks.revision.is_none() {
            ticks.all = match state(&self.paths, checked) {
                _ if self.paths.is_empty() => Some(false),
                state => state,
            };
            ticks.revision = Some(checked.revision());
        }
        ticks.all
    }

    /// The checkbox of the folder in row `i`.
    pub fn dir_checked(&self, i: usize, files: &[String], checked: &Checked) -> Option<bool> {
        self.all_checked(checked);
        let mut ticks = self.ticks(checked);
        *ticks.dirs.entry(i).or_insert_with(|| state(files, checked))
    }

    fn ticks(&self, checked: &Checked) -> std::cell::RefMut<'_, Ticks> {
        let mut ticks = self.ticks.borrow_mut();
        if ticks.revision != Some(checked.revision()) {
            *ticks = Ticks::default();
        }
        ticks
    }
}

/// All of `paths` ticked, none, or some (`None`).
fn state(paths: &[String], checked: &Checked) -> Option<bool> {
    match paths.iter().filter(|p| checked.contains(p)).count() {
        n if n == paths.len() => Some(true),
        0 => Some(false),
        _ => None,
    }
}

impl Row {
    fn place(&self) -> (SharedString, Pixels) {
        let (key, height) = match &self.what {
            What::Group { key, .. } => (format!("group-{}", key.as_str()), GROUP_PX),
            What::Dir { path, mode, .. } => (format!("dir-{}-{path}", mode.as_str()), ROW_PX),
            What::File { file, mode, .. } => (file_key(&file.path, *mode), ROW_PX),
        };
        let line = if self.last { LINE_PX } else { 0. };
        (key.into(), px(height + line))
    }
}

/// A folder's folders, then its files, each folder's own after it.
fn push_dir(
    rows: &mut Vec<What>,
    node: DirNode,
    mode: DiffMode,
    depth: usize,
    folded: &BTreeSet<String>,
) {
    for mut dir in node.dirs {
        let open = !folded.contains(&changes::dir_key(mode, &dir.path));
        rows.push(What::Dir {
            name: std::mem::take(&mut dir.name),
            path: std::mem::take(&mut dir.path),
            files: Rc::new(std::mem::take(&mut dir.file_paths)),
            mode,
            depth,
        });
        if open {
            push_dir(rows, dir, mode, depth + 1, folded);
        }
    }
    rows.extend(
        node.files
            .into_iter()
            .map(|file| What::File { file, mode, depth }),
    );
}

/// The list's rows and its place on screen, kept by the page's view.
#[derive(Default)]
pub(crate) struct ChangesList {
    rows: RefCell<Option<Rc<ChangeRows>>>,
    pub list: LongList,
}

impl ChangesList {
    /// The rows of `p`, the page's `mount`th.
    pub fn rows(&self, p: &GitPage, mount: u64) -> Rc<ChangeRows> {
        let mut kept = self.rows.borrow_mut();
        let same = |of: &Of| {
            of.mount == mount
                && of.data == p.data_revision()
                && of.by_directory == p.group_by_directory
                && of.groups == p.collapsed_groups
                && of.dirs == p.collapsed_dirs
        };
        if let Some(rows) = kept.as_ref().filter(|r| same(&r.of)) {
            return rows.clone();
        }
        let of = Of {
            mount,
            data: p.data_revision(),
            by_directory: p.group_by_directory,
            groups: p.collapsed_groups.clone(),
            dirs: p.collapsed_dirs.clone(),
        };
        let rows = Rc::new(ChangeRows::new(p, of));
        *kept = Some(rows.clone());
        rows
    }
}
