//! What happens to a workspace database that is damaged (GF652). In the TS
//! it reads as an empty one, for good: nothing can be saved in it either.
//!
//! * One that is no SQLite file at all is moved aside when a chat of its
//!   folder opens, and a new one takes its place; a notification says so.
//!   Nothing is deleted.
//! * One with damage inside stays: most of it can still be read. Doctor names
//!   it, and the copies there are.
//! * Before a migration changes a database, a copy is made next to it.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde_json::json;

use crate::{db, notifications_db, workspaces};

/// The copies kept for one database.
const COPIES: usize = 2;
const COPY: &str = ".before-v";
const DAMAGED: &str = ".damaged-";

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Makes room for a new database where `cwd`'s file is none.
pub fn repair(cwd: &str) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let path = crate::paths::db_path(cwd);
    if !is_no_database(&path) {
        return;
    }
    db::close_db(cwd);
    match set_aside(&path) {
        Ok(kept) => tell(cwd, &kept),
        Err(e) => {
            tracing::error!(target: crate::log::API, "[db] {} is damaged: {e:#}", path.display());
        }
    }
}

/// SQLite reads the file and it is none of its own, twice: another program
/// may just be replacing it.
fn is_no_database(path: &Path) -> bool {
    let none = || {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|c| c.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(())))
            .is_err_and(|e| e.sqlite_error_code() == Some(ErrorCode::NotADatabase))
    };
    none() && {
        crate::blocking::wait(|| std::thread::sleep(Duration::from_millis(200)));
        none()
    }
}

/// Moves the file aside, with what SQLite keeps next to it.
fn set_aside(path: &Path) -> anyhow::Result<PathBuf> {
    let suffix = format!("{DAMAGED}{}", crate::now_ms());
    let kept = beside(path, &suffix);
    std::fs::rename(path, &kept)?;
    for part in ["-wal", "-shm"] {
        let _ = std::fs::rename(beside(path, part), beside(&kept, part));
    }
    tracing::error!(target: crate::log::API, "[db] {} was damaged; it is now {}", path.display(), kept.display());
    Ok(kept)
}

/// The notification, in the new database.
fn tell(cwd: &str, kept: &Path) {
    let all = workspaces::list().unwrap_or_default();
    let Some(ws) = all.into_iter().find(|w| w.root_path == cwd) else {
        return;
    };
    let row = notifications_db::NewNotification {
        kind: "session_error".into(),
        title: "This workspace's saved state was damaged".into(),
        body: json!(format!(
            "Its tabs, drafts, queued messages, goals and notifications start empty. Your chats are not affected. The damaged file was kept: {}{}",
            kept.display(),
            copies_line(&db_of(kept)),
        )),
        ..Default::default()
    };
    let id = || uuid::Uuid::new_v4().to_string();
    let now = || crate::now_ms() as f64;
    if let Err(e) = notifications_db::insert_notification(cwd, &ws.id, &row, &now, &id) {
        tracing::warn!(target: crate::log::API, "[db] the notification: {e:#}");
    }
}

/// The database a file set aside was.
fn db_of(kept: &Path) -> PathBuf {
    let name = kept.to_string_lossy();
    name.rsplit_once(DAMAGED)
        .map_or(name.as_ref(), |n| n.0)
        .into()
}

fn copies_line(path: &Path) -> String {
    match copies(path).last() {
        Some((_, copy)) => format!(". An older copy: {}", copy.display()),
        None => String::new(),
    }
}

/// The copies made before migrations, oldest version first.
fn copies(path: &Path) -> Vec<(u32, PathBuf)> {
    let prefix = format!(
        "{}{COPY}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    let entries = path.parent().and_then(|d| std::fs::read_dir(d).ok());
    let mut all: Vec<(u32, PathBuf)> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let version = e.file_name().to_str()?.strip_prefix(&prefix)?.parse();
            Some((version.ok()?, e.path()))
        })
        .collect();
    all.sort();
    all
}

/// The copies follow a database whose content went to another one. One with
/// the same name stays where it is.
pub(crate) fn move_copies(from: &Path, to: &Path) {
    for (version, copy) in copies(from) {
        let there = beside(to, &format!("{COPY}{version}"));
        if !there.exists() {
            let _ = std::fs::rename(copy, there);
        }
    }
}

/// Copies a database that is about to be migrated. Best effort: a full disk
/// doesn't keep the chats from opening.
pub(crate) fn copy_before_migration(conn: &Connection, path: &Path) {
    let version = conn.query_row(
        "SELECT CAST(value AS INTEGER) FROM schema_meta WHERE key = 'version'",
        [],
        |r| r.get::<_, u32>(0),
    );
    let Ok(version @ 1..) = version else { return };
    let copy = beside(path, &format!("{COPY}{version}"));
    if version >= db::latest_version() || copy.exists() {
        return;
    }
    let partial = crate::atomic_write::random_temp_path(&copy.to_string_lossy());
    let made = conn
        .execute("VACUUM INTO ?", [&partial])
        .map_err(anyhow::Error::from)
        .and_then(|_| Ok(std::fs::rename(&partial, &copy)?));
    if let Err(e) = made {
        let _ = std::fs::remove_file(&partial);
        tracing::warn!(target: crate::log::API, "[db] no copy of {} before its migration: {e:#}", path.display());
        return;
    }
    let all = copies(path);
    for (_, old) in &all[..all.len().saturating_sub(COPIES)] {
        let _ = std::fs::remove_file(old);
    }
}

/// What is wrong with `cwd`'s database, for Doctor. `None` when it is fine,
/// not there, or can't be read for another reason.
pub(crate) fn problem(cwd: &str) -> Option<String> {
    let path = crate::paths::db_path(cwd);
    let check = || -> rusqlite::Result<String> {
        let c = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        c.busy_timeout(Duration::from_secs(1))?;
        c.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
    };
    let damaged = match check() {
        Ok(answer) => answer != "ok",
        Err(e) => matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
        ),
    };
    damaged.then(|| {
        format!(
            "{} is damaged, so tabs, drafts, queued messages, goals, tasks or notifications may be missing. Your chats are not affected{}",
            path.display(),
            copies_line(&path),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{Mode, open_path};

    #[test]
    fn a_migration_leaves_a_copy_of_the_old_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".claudius.db");
        let sql = "CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO schema_meta VALUES ('version', '0')";
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        drop(open_path(&path, Mode::ReadWrite).unwrap());
        assert!(copies(&path).is_empty(), "a new database needs none");

        // The last migration again: as one that fails leaves it.
        let last = db::latest_version();
        let back = |v: u32| {
            let c = Connection::open(&path).unwrap();
            c.execute(
                "UPDATE schema_meta SET value = ? WHERE key = 'version'",
                [v.to_string()],
            )
            .unwrap();
            copy_before_migration(&c, &path);
        };
        for v in [last - 3, last - 2, last - 1, last] {
            back(v);
        }
        let kept: Vec<u32> = copies(&path).into_iter().map(|c| c.0).collect();
        assert_eq!(kept, [last - 2, last - 1]);
        let c = Connection::open(beside(&path, &format!("{COPY}{}", last - 1))).unwrap();
        let v: String = c
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, (last - 1).to_string());
    }
}
