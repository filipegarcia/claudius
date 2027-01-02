//! Where a session's transcript is, and deleting it: the SDK's `fs` lookup
//! behind `getSessionInfo` / `getSessionMessages`, `forkSession` and
//! `renameSession`, and `deleteSession` (`F2e` → `T4` / `L2e`), SDK 0.3.299
//! without a `sessionStore`.
//!
//! Every lookup goes through [`each_dir`]. `paths::encode_project_dir` names
//! Claudius's own data and must not be used to find a transcript.
//!
//! - **Find** (`fs`): with a `dir`, its realpath (NFC on macOS; the text as
//!   given when that fails), then that path's project dirs (`Hn`: the exact
//!   name, the `CLAUDE_CODE_PROJECT_DIR_NAME` one, the hashed 200-char
//!   siblings holding a transcript of the same cwd), then those of every
//!   other `git worktree list` entry (`GEe`). Without one, every name in
//!   `<config>/projects`, sorted, files included. The first `<id>.jsonl`
//!   whose `stat` (through links) has a size over 0 wins, even a directory,
//!   which then reads as nothing. Its project path (the info's `cwd`
//!   fallback) is the resolved dir, or the worktree it was found under.
//! - **Delete**: the same dirs for a `dir` (the worktrees' not deduped),
//!   else every directory or symlink in `<config>/projects`. In the first
//!   one whose `<id>.jsonl` stats with a size over 0 (a missing file or a
//!   parent that isn't a directory is passed over; any other `stat` error is
//!   thrown), the file goes with `rm(…, {force})` (a directory is
//!   `ERR_FS_EISDIR`; a link is unlinked, not followed), then `<id>` with
//!   `rm(…, {recursive, force})` (Node's rimraf, a link again unlinked).
//!   Before it, each dir looked in loses its `<id>.jsonl.superseded-rc-*`;
//!   after it, once no project has a transcript of the chat, those dirs lose
//!   `<id>` and `<id>.superseded-<n>`, unless a link leads there. Database
//!   rows and live sessions are left alone (`chat_data` has the rows). Errors
//!   are the thrown `message`s.
//!
//! Every path is `<projects>/<name>/<id>…`, with `id` a UUID and `name` an
//! encoded cwd or a directory entry, so none leaves `<projects>` by its
//! text; each fs call still checks that it stays inside. Symlinks are
//! followed as the SDK follows them (PORT_PLAN "Mirrored TS bugs", T08a).

use std::cell::OnceCell;
use std::path::{Path, PathBuf};

use crate::node_fs::{self, FsError};
use crate::node_path;
use crate::sessions_list::{self, ListEnv};
use crate::sessions_store::is_uuid;

/// A transcript [`find`] picked.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub file: PathBuf,
    /// The resolved `dir` or the worktree it was found under (`None`
    /// without a `dir`).
    pub project_path: Option<String>,
    /// Its `stat` size.
    pub size: u64,
}

/// `<projects>/` as a resolved prefix.
fn projects_base(env: &ListEnv) -> String {
    format!(
        "{}/",
        node_path::resolve(&[&env.projects.to_string_lossy()])
    )
}

/// `l(d, p)` in `fs`: `<d>/<id>.jsonl` when it stats with a size over 0.
fn probe(base: &str, dir: &Path, file_name: &str, project_path: Option<&str>) -> Option<Found> {
    let target = node_path::resolve(&[&dir.to_string_lossy(), file_name]);
    if !target.starts_with(base) {
        return None;
    }
    let meta = std::fs::metadata(&target).ok()?;
    (meta.len() > 0).then(|| Found {
        file: PathBuf::from(target),
        project_path: project_path.map(str::to_owned),
        size: meta.len(),
    })
}

/// Each project dir the SDK looks in for `dir`'s transcripts, in its order,
/// until `f` answers. `f` also gets the resolved `dir` or worktree. Git runs
/// only when none of the dir's own ones answered. No `dir`, or `""`, is
/// every entry of `<projects>`.
fn each_dir<T>(
    dir: Option<&str>,
    env: &ListEnv,
    f: impl FnMut(&Path, Option<&str>) -> Option<T>,
) -> Option<T> {
    each_dir_among(dir, env, &OnceCell::new(), f)
}

/// [`each_dir`], with `dir`'s worktrees kept in `worktrees` once asked for.
fn each_dir_among<T>(
    dir: Option<&str>,
    env: &ListEnv,
    worktrees: &OnceCell<Vec<String>>,
    mut f: impl FnMut(&Path, Option<&str>) -> Option<T>,
) -> Option<T> {
    let Some(dir) = dir.filter(|d| !d.is_empty()) else {
        return sessions_list::read_dir_sorted(&env.projects)?
            .iter()
            .find_map(|(name, _)| f(&env.projects.join(name), None));
    };
    let d = sessions_list::resolved(dir);
    let mut within = |p: &str| {
        sessions_list::project_dirs(p, env)
            .iter()
            .find_map(|x| f(x, Some(p)))
    };
    if let Some(hit) = within(&d) {
        return Some(hit);
    }
    worktrees
        .get_or_init(|| sessions_list::git_worktrees(&d))
        .iter()
        .filter(|w| **w != d)
        .find_map(|w| within(w))
}

/// `fs(id, dir)`: the transcript `getSessionInfo` / `getSessionMessages`
/// read. The caller has checked `session_id` is a UUID.
pub fn find(session_id: &str, dir: Option<&str>, env: &ListEnv) -> Option<Found> {
    find_among(session_id, dir, env, &OnceCell::new())
}

/// [`find`] for one of several chats of `dir`: `worktrees` is shared by their
/// lookups, so git runs once for all that `dir`'s own folders don't hold.
pub(crate) fn find_among(
    session_id: &str,
    dir: Option<&str>,
    env: &ListEnv,
    worktrees: &OnceCell<Vec<String>>,
) -> Option<Found> {
    let base = projects_base(env);
    let file_name = format!("{session_id}.jsonl");
    each_dir_among(dir, env, worktrees, |d, p| probe(&base, d, &file_name, p))
}

/// `XJe(id, dir)` (0.3.358), `forkSession`'s: the first copy that can be read
/// and isn't empty, with its bytes. The caller has checked the id.
pub fn read_source(
    session_id: &str,
    dir: Option<&str>,
    env: &ListEnv,
) -> Option<(PathBuf, Vec<u8>)> {
    let base = projects_base(env);
    let file_name = format!("{session_id}.jsonl");
    each_dir(dir, env, |d, _| {
        let target = node_path::resolve(&[&d.to_string_lossy(), &file_name]);
        // Not a FIFO: reading one would wait for a writer.
        if !target.starts_with(&base) || !std::fs::metadata(&target).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let bytes = std::fs::read(&target).ok().filter(|b| !b.is_empty())?;
        Some((PathBuf::from(target), bytes))
    })
}

/// `Zde` / `FO` (0.3.358), `renameSession`'s: append `line` to the first copy
/// that isn't empty. `Ok(false)`: there is none. A copy that can't be opened
/// or written ends the search with that error. The caller has checked the id.
pub fn append(
    session_id: &str,
    dir: Option<&str>,
    line: &str,
    env: &ListEnv,
) -> Result<bool, FsError> {
    use std::io::Write;
    let base = projects_base(env);
    let file_name = format!("{session_id}.jsonl");
    each_dir(dir, env, |d, _| {
        let target = node_path::resolve(&[&d.to_string_lossy(), &file_name]);
        if !target.starts_with(&base) {
            return None;
        }
        let mut file = match std::fs::OpenOptions::new().append(true).open(&target) {
            Ok(file) => file,
            Err(e) if matches!(node_fs::code(&e).as_deref(), Some("ENOENT" | "ENOTDIR")) => {
                return None;
            }
            Err(e) => return Some(Err(FsError::new(&e, "open", Some(&target), None))),
        };
        match file.metadata() {
            Ok(m) if m.len() == 0 => return None,
            Ok(_) => {}
            Err(e) => return Some(Err(FsError::new(&e, "fstat", None, None))),
        }
        let written = file.write_all(line.as_bytes());
        Some(
            written
                .map(|()| true)
                .map_err(|e| FsError::new(&e, "write", None, None)),
        )
    })
    .unwrap_or(Ok(false))
}

/// `L2e`: the project dirs a delete looks in, in order.
fn delete_dirs(dir: Option<&str>, env: &ListEnv) -> Vec<PathBuf> {
    let Some(dir) = dir else {
        let Some(entries) = sessions_list::read_dir_sorted(&env.projects) else {
            return vec![];
        };
        return entries
            .into_iter()
            .filter(|(_, e)| e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink()))
            .map(|(name, _)| env.projects.join(name))
            .collect();
    };
    let r = sessions_list::resolved(dir);
    let mut dirs = sessions_list::project_dirs(&r, env);
    for wt in sessions_list::git_worktrees(&r) {
        if wt != r {
            dirs.extend(sessions_list::project_dirs(&wt, env));
        }
    }
    dirs
}

/// `Obt`: the copies of a transcript that another one took the place of.
fn remove_replaced(base: &str, dir: &str, session_id: &str) -> Result<(), String> {
    let prefix = format!("{session_id}.jsonl.superseded-rc-");
    for name in node_fs::readdir(dir).unwrap_or_default() {
        let file = node_path::resolve(&[dir, &name]);
        if name.starts_with(&prefix) && file.starts_with(base) {
            node_fs::rm_force(&file).map_err(|e| e.message)?;
        }
    }
    Ok(())
}

/// The chat's own folders left in `dirs`, `<id>` and `<id>.superseded-<n>`.
/// None while a project has a transcript of it, or can't be read.
fn leftover_folders(dirs: &[String], session_id: &str, env: &ListEnv) -> Vec<String> {
    let projects = env.projects.to_string_lossy();
    let Ok(all) = node_fs::readdir(&projects) else {
        return Vec::new();
    };
    let own = |name: &str| {
        name == session_id
            || name
                .strip_prefix(session_id)
                .and_then(|n| n.strip_prefix(".superseded-"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let prefix = format!("{session_id}.").to_ascii_lowercase();
    let transcript = |name: &str| {
        let name = name.to_ascii_lowercase();
        name.strip_prefix(&prefix)
            .is_some_and(|rest| rest.contains("jsonl"))
    };
    let mut found = Vec::new();
    let others = all.iter().map(|n| node_path::join(&[&projects, n]));
    let others: Vec<String> = others.filter(|d| !dirs.contains(d)).collect();
    for (i, dir) in dirs.iter().chain(&others).enumerate() {
        let searched = i < dirs.len();
        if !searched && found.is_empty() {
            break;
        }
        let names = match node_fs::readdir(dir) {
            Ok(names) => names,
            Err(e) if node_fs::code(&e).as_deref() == Some("ENOTDIR") => continue,
            Err(_) => return Vec::new(),
        };
        if names.iter().any(|n| transcript(n)) {
            return Vec::new();
        }
        if searched {
            let own = names.iter().filter(|n| own(n));
            found.extend(own.map(|n| node_path::join(&[dir, n])));
        }
    }
    found
}

/// Whether `folder` is `<config>/projects/<project>/<name>` without a link on
/// the way.
fn is_in_place(folder: &str) -> bool {
    let project = node_path::dirname(folder);
    let projects = node_path::dirname(&project);
    let plain = |p: &str| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir());
    let real = |p: &str| std::fs::canonicalize(p).ok();
    let config = real(&node_path::dirname(&projects));
    plain(&project)
        && plain(&projects)
        && real(&project)
            .and_then(|p| Some(p.parent()?.parent()?.to_owned()))
            .is_some_and(|p| Some(p) == config)
}

/// `deleteSession(id, { dir })` (`Gde`, 0.3.358): `Err` is the thrown error's
/// `message`.
pub fn delete(session_id: &str, dir: Option<&str>, env: &ListEnv) -> Result<(), String> {
    if !is_uuid(session_id) {
        return Err(format!("Invalid sessionId: {session_id}"));
    }
    let base = projects_base(env);
    let file_name = format!("{session_id}.jsonl");
    let dirs: Vec<String> = delete_dirs(dir, env)
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    let mut deleted = false;
    for d in &dirs {
        remove_replaced(&base, d, session_id)?;
        let file = node_path::resolve(&[d, &file_name]);
        if !file.starts_with(&base) {
            continue;
        }
        match std::fs::metadata(&file) {
            Err(e) if matches!(node_fs::code(&e).as_deref(), Some("ENOENT" | "ENOTDIR")) => {
                continue;
            }
            Err(e) => return Err(FsError::new(&e, "stat", Some(&file), None).message),
            Ok(m) if m.len() == 0 => continue,
            Ok(_) => {}
        }
        record_deleted_transcript(&file, env);
        node_fs::rm_force(&file).map_err(|e| e.message)?;
        let sidecar = node_path::resolve(&[d, session_id]);
        if sidecar.starts_with(&base) {
            node_fs::rm_recursive(&sidecar, true).map_err(|e| e.message)?;
        }
        deleted = true;
        break;
    }
    // SDK 0.3.352: if `.jsonl` is already gone but its tombstone exists (`Hie`),
    // retry removing any leftover sidecar directory.
    let mut left: Vec<String> = Vec::new();
    for d in dirs.iter().filter(|_| !deleted) {
        let file = node_path::resolve(&[d, &file_name]);
        if file.starts_with(&base) && has_deleted_tombstone(&file, env) {
            left.push(node_path::join(&[d, session_id]));
        }
    }
    if deleted || !left.is_empty() {
        // The dirs after the one it was deleted from weren't looked in.
        for d in &dirs {
            let file = node_path::resolve(&[d, &file_name]);
            if std::fs::symlink_metadata(&file).is_err() {
                remove_replaced(&base, d, session_id)?;
            }
        }
        for folder in leftover_folders(&dirs, session_id, env) {
            if !left.contains(&folder) {
                left.push(folder);
            }
        }
    }
    for folder in left {
        let folder = node_path::resolve(&[&folder]);
        if !folder.starts_with(&base) || !is_in_place(&folder) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&folder) else {
            continue;
        };
        if meta.file_type().is_dir() {
            node_fs::rm_recursive(&folder, true).map_err(|e| e.message)?;
        }
        deleted = true;
    }
    if deleted {
        return Ok(());
    }
    Err(match dir {
        Some(d) => format!("Session {session_id} not found in project directory for {d}"),
        None => format!("Session {session_id} not found in any project directory"),
    })
}

fn tombstone_hash(key: &str) -> String {
    use sha2::{Digest, Sha256};

    let mut h = Sha256::new();
    h.update(key.to_lowercase().as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// SDK 0.3.352 `Uie(file)`: `<config_dir>/state/deleted-transcripts/<sha256(proj/file)>`.
fn scoped_tombstone_path(file: &str, env: &ListEnv) -> Option<PathBuf> {
    let config_dir = env.projects.parent()?;
    let path = std::path::Path::new(file);
    let base = path.file_name()?.to_str()?;
    let proj = path.parent()?.file_name()?.to_str()?;
    Some(
        config_dir
            .join("state")
            .join("deleted-transcripts")
            .join(tombstone_hash(&format!("{proj}/{base}"))),
    )
}

/// SDK 0.3.352 `Hie(file)`: whether the scoped tombstone exists.
fn has_deleted_tombstone(file: &str, env: &ListEnv) -> bool {
    scoped_tombstone_path(file, env).is_some_and(|p| std::fs::metadata(p).is_ok())
}

/// SDK 0.3.352 `Qie(file)` / `Fie([file])`: best-effort 0-byte tombstone files
/// under `<config_dir>/state/deleted-transcripts/` for both `<proj>/<file>` and
/// `<file>`, hashed with lowercase SHA-256.
fn record_deleted_transcript(file: &str, env: &ListEnv) {
    let Some(config_dir) = env.projects.parent() else {
        return;
    };
    let dir = config_dir.join("state").join("deleted-transcripts");
    // The SDK's modes: the owner's alone.
    let mut make = std::fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    let _ = make.create(&dir);
    let path = std::path::Path::new(file);
    let Some(base) = path.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let mut keys = Vec::with_capacity(3);
    if let Some(parent) = path.parent() {
        if let Some(proj) = parent.file_name().and_then(|s| s.to_str()) {
            keys.push(format!("{proj}/{base}"));
            if let Ok(real_parent) = std::fs::canonicalize(parent)
                && let Some(real_proj) = real_parent.file_name().and_then(|s| s.to_str())
                && real_proj != proj
            {
                keys.push(format!("{real_proj}/{base}"));
            }
        }
    }
    keys.push(base.to_owned());
    for key in keys {
        let mut mark = std::fs::OpenOptions::new();
        mark.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut mark, 0o600);
        // One that is there already counts from now.
        if let Ok(mark) = mark.open(dir.join(tombstone_hash(&key))) {
            let _ = mark.set_modified(std::time::SystemTime::now());
        }
    }
}
