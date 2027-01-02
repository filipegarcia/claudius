//! What belongs to a customization, and how a file of it is written: the one
//! place the copy, the diff, publish, revert and sync share (GF248, GF496).
//!
//! * [`belongs`]: the paths a customization is made of. Git's own files,
//!   other worktrees, Claudius's state, secrets and build output belong to
//!   the checkout they are in, so they are never copied, compared or written.
//! * [`plan`]: what a publish writes. A file counts as the user's edit only
//!   if it differs from the base manifest, and it may replace the live file
//!   only if that is still the base, or what this customization published
//!   itself. Otherwise both sides changed it, which is a conflict.
//! * [`put`]: one file, only over what the caller looked at, whole or not at
//!   all.
//! * [`change`]: one change to the live source or a customization at a time.
//!
//! The TS has none of this: it writes every file that differs. Its records
//! keep their shape, and [`crate::customizations::hash_tree`] still walks the
//! TS's own list, because the TS compares that hash at its start.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use serde_json::{Value, json};

use crate::customization_bootstrap::{SKIP_DIRS, SKIP_FILES};
use crate::customization_manifest::{file_hash, read_manifest};
use crate::customizations::{DiffError, Store, hash_file, hash_file_or_null, walk};
use crate::node_fs::{self, FsError};
use crate::{collate, node_path};

/// Something the user has to sort out first: nothing was written (409).
#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

// ---- what belongs to a customization ----------------------------------------------

/// A folder, by its `/`-joined path below the source's root.
fn dir_belongs(rel: &str) -> bool {
    let (parent, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    if SKIP_DIRS.contains(&name) || name == ".claudius" {
        return false;
    }
    let parent_name = parent.rsplit('/').next().unwrap_or(parent);
    match name {
        "worktrees" => parent_name != ".claude",
        // Cargo's, of either workspace.
        "target" => !(parent_name == "rust" || parent.ends_with("rust/app")),
        _ => true,
    }
}

fn file_belongs(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    !(SKIP_FILES.contains(&name)
        // A linked worktree's `.git` is a file that names the real one.
        || name == ".git"
        // One of [`put`]'s that a crash left.
        || name.starts_with(".claudius-") && name.ends_with(".tmp")
        || name.starts_with(".claudius.db")
        || (name == ".env" || name.starts_with(".env.")) && name != ".env.example"
        || rel == ".claude/scheduled_tasks.json"
        || rel.ends_with("/.claude/scheduled_tasks.json"))
}

/// Whether the file `rel` (`/`-joined, below the root) is part of a
/// customization.
pub fn belongs(rel: &str) -> bool {
    file_belongs(rel)
        && rel
            .match_indices('/')
            .all(|(i, _)| i == 0 || dir_belongs(&rel[..i]))
}

/// The files under `root` that [`belongs`] takes, sorted as
/// [`crate::customizations::list_source_files`] sorts.
pub fn list_files(root: &str) -> Result<Vec<String>, FsError> {
    walk(root, dir_belongs, file_belongs)
}

// ---- one change at a time ---------------------------------------------------------

static CHANGE: Mutex<Option<&'static str>> = Mutex::new(None);

/// Held while a publish, revert, sync, delete, app build or update runs.
pub struct Change {
    /// The checkout's lock, against other processes.
    _checkout: Option<crate::updater::lock::Lease>,
}

impl Drop for Change {
    fn drop(&mut self) {
        *lock(&CHANGE) = None;
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Start the change `what` ("publish", ...), unless another one runs.
pub fn change(what: &'static str) -> Result<Change, Refused> {
    let mut running = lock(&CHANGE);
    if let Some(other) = *running {
        let other = match other {
            UPDATE => "An update".to_owned(),
            APP_BUILD => "An app build".to_owned(),
            other => format!("A customization {other}"),
        };
        return Err(Refused(format!(
            "{other} is still running. Wait for it to finish, then try again."
        )));
    }
    *running = Some(what);
    Ok(Change { _checkout: None })
}

pub const UPDATE: &str = "update";
pub const APP_BUILD: &str = "app build";

/// How long [`change_in`] waits for another process: it may only be checking
/// for an update, which takes a few seconds.
const OTHER_PROCESS: Duration = Duration::from_secs(10);

/// [`change`], and no other process at work on the checkout `live` either
/// (GF443). It holds the updater's lock there, which the TS server's updater
/// takes too. Blocks.
pub fn change_in(live: &str, what: &'static str) -> Result<Change, Refused> {
    let mut change = change(what)?;
    let start = Instant::now();
    loop {
        change._checkout = crate::updater::lock::hold(live);
        if change._checkout.is_some() {
            return Ok(change);
        }
        if start.elapsed() > OTHER_PROCESS {
            return Err(Refused(
                "An update is still running in another Claudius process. Wait for it to finish, then try again."
                    .to_owned(),
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

// ---- conflicts the user is dealing with -------------------------------------------

type Reviewed = HashMap<(String, String), Option<String>>;

/// The live file (its hash, `None` for deleted) that each conflict was handed
/// to "Auto-fix" with, by customization and path. A merged file still differs
/// from both sides, so this is how a publish knows that it was looked at. In
/// memory only: after a restart "Auto-fix" is asked for again.
static REVIEWED: LazyLock<Mutex<Reviewed>> = LazyLock::new(Mutex::default);

/// "Auto-fix" was given `path` with this live file.
pub fn reviewed(root: &str, id: &str, path: &str, live: Option<&str>) {
    let key = (format!("{root}/{id}"), path.to_owned());
    lock(&REVIEWED).insert(key, live.map(str::to_owned));
}

fn was_reviewed(root: &str, id: &str, path: &str, live: Option<&str>) -> bool {
    let key = (format!("{root}/{id}"), path.to_owned());
    lock(&REVIEWED)
        .get(&key)
        .is_some_and(|h| h.as_deref() == live)
}

// ---- what a publish writes --------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub custom: String,
    /// `None`: the live source has no such file.
    pub live: Option<String>,
}

#[derive(Debug, Default)]
pub struct Plan {
    /// The user's edits, safe to write.
    pub write: Vec<Edit>,
    /// Edited here, and changed in the live source too.
    pub conflicts: Vec<Edit>,
    /// Edited here, and a link in the live source, or in a linked folder.
    pub links: Vec<Edit>,
    /// Not edited here: the live source is newer.
    pub outdated: usize,
    pub identical: usize,
}

impl Plan {
    /// Every file the user edited.
    pub fn edits(&self) -> impl Iterator<Item = &Edit> {
        self.write.iter().chain(&self.conflicts).chain(&self.links)
    }

    /// `computeDiff`'s shape, with only what the user edited.
    pub fn to_diff(&self) -> Value {
        let mut all: Vec<&Edit> = self.edits().collect();
        all.sort_by(|a, b| collate::locale_compare(&a.path, &b.path));
        let added = all.iter().filter(|e| e.live.is_none()).count();
        json!({
            "changedFiles": all.len() - added,
            "addedFiles": added,
            "identicalFiles": self.identical + self.outdated,
            "files": all.iter().map(|e| json!({
                "path": e.path,
                "kind": if e.live.is_none() { "added" } else { "changed" },
                "customHash": e.custom,
                "baseHash": e.live,
            })).collect::<Vec<_>>(),
        })
    }
}

fn is_active(p: &Value) -> bool {
    p.get("revertedAt").is_none_or(Value::is_null)
}

/// A publish that stopped before its end.
pub fn is_cut_off(p: &Value) -> bool {
    is_active(p) && p.get("inProgress") == Some(&json!(true))
}

fn diff_error(e: DiffError) -> anyhow::Error {
    crate::customization_publish::diff_error(e)
}

/// The files of a publish record: `(path, baseHash, customHash)`.
pub fn record_files(p: &Value) -> impl Iterator<Item = (&str, Option<&str>, Option<&str>)> {
    let files = p.get("files").and_then(Value::as_array);
    files.into_iter().flatten().filter_map(|f| {
        let hash = |key: &str| f.get(key).and_then(Value::as_str);
        Some((
            f.get("path")?.as_str()?,
            hash("baseHash"),
            hash("customHash"),
        ))
    })
}

/// Whether `root/rel` or a folder on its way there is a link.
fn in_a_link(root: &str, rel: &str) -> bool {
    let ends = rel.match_indices('/').map(|(i, _)| i).chain([rel.len()]);
    ends.into_iter().any(|end| {
        std::fs::symlink_metadata(node_path::join(&[root, &rel[..end]]))
            .is_ok_and(|m| m.file_type().is_symlink())
    })
}

/// What publishing the customization `id` over `live` would write. Without a
/// readable base manifest nothing says who changed a file that differs, so
/// each of those is a conflict.
pub fn plan(store: &Store, live: &str, id: &str) -> anyhow::Result<Plan> {
    let src = node_path::resolve(&[&store.customization_src_dir(id)]);
    if !src.starts_with(&format!("{}/", store.root())) {
        return Err(diff_error(DiffError::Outside));
    }
    let base = match read_manifest(store, id)? {
        Some(m) => m.get("files").cloned().unwrap_or(Value::Null),
        None => Value::Null,
    };
    // What this customization put there itself, the newest last.
    let mut ours: HashMap<String, String> = HashMap::new();
    for p in store.active_publishes_ordered()? {
        if p.get("customizationId") != Some(&json!(id)) {
            continue;
        }
        for (path, _, custom) in record_files(&p) {
            if let Some(custom) = custom {
                ours.insert(path.to_owned(), custom.to_owned());
            }
        }
    }
    let fs = |e: FsError| anyhow!(e.message);
    let mut out = Plan::default();
    for path in list_files(&src).map_err(fs)? {
        let custom = hash_file(&node_path::join(&[&src, &path])).map_err(fs)?;
        let at = hash_file_or_null(&node_path::join(&[live, &path])).map_err(fs)?;
        let was = file_hash(&base, &path);
        let edit = Edit {
            path,
            custom,
            live: at,
        };
        let now = edit.live.as_deref();
        if now == Some(&edit.custom) {
            out.identical += 1;
        } else if was.as_str() == Some(&edit.custom)
            && now.is_none_or(|now| ours.get(&edit.path).is_none_or(|o| o != now))
        {
            out.outdated += 1;
        } else if in_a_link(live, &edit.path) {
            out.links.push(edit);
        } else if now == was.as_str() && (now.is_some() || was.is_null())
            || now.is_some() && now == ours.get(&edit.path).map(String::as_str)
            || was_reviewed(store.root(), id, &edit.path, now)
        {
            out.write.push(edit);
        } else {
            out.conflicts.push(edit);
        }
    }
    Ok(out)
}

// ---- writing ----------------------------------------------------------------------

/// Copy `src`, whose hash must be `expect`, to `dst`, which must still be
/// what the caller saw (`was`: its hash, `None` for no file). It is written
/// beside `dst` and renamed over it, so a full disk leaves the old file, and
/// a program that runs keeps its own.
pub fn put(src: &str, expect: &str, dst: &str, was: Option<&str>) -> anyhow::Result<()> {
    static N: AtomicU64 = AtomicU64::new(0);
    let fs = |e: FsError| anyhow!(e.message);
    let seen = |dst: &str| -> anyhow::Result<()> {
        if std::fs::symlink_metadata(dst).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(anyhow!("{dst} is a link"));
        }
        if hash_file_or_null(dst).map_err(fs)?.as_deref() != was {
            return Err(anyhow!("{dst} was changed meanwhile"));
        }
        Ok(())
    };
    seen(dst)?;
    let dir = node_path::dirname(dst);
    node_fs::mkdir_recursive(&dir, 0o777).map_err(fs)?;
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tmp = node_path::join(&[&dir, &format!(".claudius-{}-{n}.tmp", std::process::id())]);
    let done = node_fs::copy_file(src, &tmp).map_err(fs).and_then(|()| {
        if hash_file(&tmp).map_err(fs)? != expect {
            return Err(anyhow!("{src} was changed meanwhile"));
        }
        seen(dst)?;
        node_fs::rename(&tmp, dst).map_err(fs)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

// ---- copies made before this rule -------------------------------------------------

/// What a customization's copy at `src` still has that acts on the checkout
/// at `live`: the daemon's state, with which `make down` in the copy stops
/// the real app, and a linked worktree's `.git` file, with which Git there
/// changes the real branch (GF444, GF496); and the checkout's own settings,
/// which [`belongs`] leaves out of a new copy. Only a file that is still the
/// live one, byte for byte, goes: the copy's own daemon has its own.
pub fn drop_live_handles(live: &str, src: &str) {
    let mut rels: Vec<String> = [
        ".git",
        ".claudius/claudiusd.state",
        ".claudius/claudius.pid",
        ".claudius/access-token",
        ".claudius/sdk-updater/env",
    ]
    .map(str::to_owned)
    .into();
    let here = std::fs::read_dir(src).into_iter().flatten().flatten();
    rels.extend(
        here.filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.starts_with(".env") && !file_belongs(name)),
    );
    for rel in &rels {
        let copy = node_path::join(&[src, rel]);
        let is_file = std::fs::symlink_metadata(&copy).is_ok_and(|m| m.is_file());
        if !is_file {
            continue;
        }
        let real = std::fs::read(node_path::join(&[live, rel]));
        let same = real.is_ok_and(|real| std::fs::read(&copy).is_ok_and(|c| c == real));
        if same && std::fs::remove_file(&copy).is_ok() {
            tracing::info!("removed {copy}: it belongs to {live}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_belongs_to_a_customization() {
        for yes in [
            "app/page.tsx",
            ".claude/skills/a/SKILL.md",
            ".gitignore",
            ".env.example",
            "docs/worktrees/a.md",
            "lib/target/a.ts",
            "rust/crates/a/src/target.rs",
            "app/release-notes.ts",
            "release",
        ] {
            assert!(belongs(yes), "{yes}");
        }
        for no in [
            ".git",
            ".git/HEAD",
            "sub/.git",
            ".claude/worktrees/w/app/page.tsx",
            ".claude/scheduled_tasks.json",
            ".claude/scheduled_tasks.lock",
            ".claudius/claudiusd.state",
            ".claudius.db-wal",
            ".env",
            ".env.local",
            "rust/target/debug/claudius",
            "rust/app/target/x",
            "node_modules/a/index.js",
            ".next-e2e/x",
            "release/mac/x",
            "a/.DS_Store",
        ] {
            assert!(!belongs(no), "{no}");
        }
    }
}
