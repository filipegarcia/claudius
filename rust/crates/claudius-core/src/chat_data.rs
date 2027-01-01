//! What Claudius keeps of a chat beside its transcript, removed with it
//! (GF159): its rows in every project's `.claudius.db`, and
//! the pictures no other chat has.
//!
//! Kept: what the chat cost (`session_usage`, which the Cost page adds up)
//! and the feedback someone sent about it.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use rusqlite::{Connection, params};

use crate::db::{self, Mode};
use crate::log::API;
use crate::{asset_ingest, asset_store, node_fs, paths, project_folders, workspaces};

/// The tables with a `session_id`, but `session_usage` and `feedback`.
const TABLES: [&str; 9] = [
    "session_tasks",
    "prompt_drafts",
    "queued_messages",
    "notifications",
    "suggested_messages",
    "goal_messages",
    "loop_ticks",
    "session_notification_prefs",
    "asset_uses",
];

/// A transcript larger than this isn't searched for pictures
/// (`asset_ingest` can't read it), so a project with one keeps them all.
const READABLE: u64 = 500_000_000;

/// Held while a picture gets a use, and while one without any is removed.
pub(crate) static PICTURES: Mutex<()> = Mutex::new(());

/// Pictures a removed chat used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pictures {
    /// The project whose store they are in.
    pub cwd: String,
    /// Each one's hash and media type.
    pub all: Vec<(String, String)>,
}

/// Removes the rows of a chat that has no transcript left. `dir` is the
/// project it was deleted from. What can't be changed is logged.
pub fn remove(session_id: &str, dir: Option<&str>) -> Vec<Pictures> {
    let Ok(projects) = std::fs::read_dir(paths::claude_home().join("projects")) else {
        return Vec::new();
    };
    let mut pictures = Vec::new();
    for project in projects.flatten() {
        let file = project.path().join(".claudius.db");
        if !file.is_file() {
            continue;
        }
        match remove_rows(&file, session_id) {
            Ok(all) if all.is_empty() => {}
            Ok(all) => {
                if let Some(cwd) = project_of(&file, dir) {
                    pictures.push(Pictures { cwd, all });
                }
            }
            Err(e) => {
                tracing::warn!(target: API, "[chat-data] {}: {e:#}", file.display());
            }
        }
    }
    pictures
}

/// The chat's rows in one database, in one transaction. Answers the pictures
/// it used.
fn remove_rows(file: &Path, session_id: &str) -> anyhow::Result<Vec<(String, String)>> {
    let cursor = asset_ingest::meta_key(session_id);
    let held = {
        let conn = db::open_path(file, Mode::ReadOnly)?;
        let any = |sql: &str, key: &str| {
            let row = conn.query_row(sql, [key], |_| Ok(()));
            row.is_ok()
        };
        // An older database has fewer tables.
        TABLES.iter().any(|t| {
            any(
                &format!("SELECT 1 FROM {t} WHERE session_id = ?"),
                session_id,
            )
        }) || any("SELECT 1 FROM sessions WHERE id = ?", session_id)
            || any("SELECT 1 FROM schema_meta WHERE key = ?", &cursor)
    };
    if !held {
        return Ok(Vec::new());
    }
    let mut conn = db::open_path(file, Mode::ReadWrite)?;
    let pictures = {
        let tx = conn.transaction()?;
        let pictures = tx
            .prepare(
                "SELECT DISTINCT a.hash, a.media_type FROM assets a
                 JOIN asset_uses u ON u.asset_hash = a.hash
                 WHERE u.session_id = ? AND a.media_type LIKE 'image/%'",
            )?
            .query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        for table in TABLES {
            tx.execute(
                &format!("DELETE FROM {table} WHERE session_id = ?"),
                [session_id],
            )?;
        }
        tx.execute("DELETE FROM sessions WHERE id = ?", [session_id])?;
        tx.execute("DELETE FROM schema_meta WHERE key = ?", [&cursor])?;
        tx.commit()?;
        pictures
    };
    // What was deleted is still in the log until it is emptied.
    if let Err(e) = empty_log(&conn) {
        tracing::debug!(target: API, "[chat-data] {}: {e}", file.display());
    }
    Ok(pictures)
}

fn empty_log(conn: &Connection) -> rusqlite::Result<()> {
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

/// The project whose database `file` is. `None` when it isn't known, and when
/// several share it: then not every chat with its pictures is known either.
fn project_of(file: &Path, dir: Option<&str>) -> Option<String> {
    let stored = workspaces::list_raw().ok()?;
    let roots = stored.iter().filter_map(|w| w.get("rootPath")?.as_str());
    let mut cwds: Vec<&str> = roots
        .chain(dir)
        .filter(|c| paths::db_path(c) == file)
        .collect();
    cwds.sort_unstable();
    cwds.dedup();
    match cwds[..] {
        [cwd] => Some(cwd.to_owned()),
        _ => None,
    }
}

/// Removes those of `pictures` that no chat uses. The chats' transcripts are
/// searched first, as a picture can be known from one only; while one of them
/// can't be read, every picture stays. It can take long.
pub fn remove_pictures(pictures: &Pictures) -> anyhow::Result<usize> {
    let Pictures { cwd, all } = pictures;
    asset_ingest::backfill_project(cwd)?;
    if !every_chat_is_readable(cwd) {
        return Ok(0);
    }
    let db = db::open_db(cwd, Mode::ReadWrite)?;
    let mut removed = 0;
    for (hash, media_type) in all {
        let _held = PICTURES.lock().unwrap_or_else(PoisonError::into_inner);
        let unused = db.with(|c| {
            c.execute(
                "DELETE FROM assets WHERE hash = ?1 AND NOT EXISTS
                 (SELECT 1 FROM asset_uses WHERE asset_hash = ?1)",
                params![hash],
            )
        })?;
        if unused == 0 {
            continue;
        }
        match asset_store::delete_asset(cwd, hash, media_type) {
            Ok(_) => removed += 1,
            Err(e) => tracing::warn!(target: API, "[chat-data] {}", e.message),
        }
    }
    Ok(removed)
}

/// Whether `backfill_project` found every picture of the project's chats: it
/// passes over a transcript it can't read, and over the second of two with
/// one name.
fn every_chat_is_readable(cwd: &str) -> bool {
    let Some(folders) = project_folders::of(&crate::workspace_relocate::projects_base(), cwd)
    else {
        return false;
    };
    let mut names = HashSet::new();
    folders.iter().all(|folder| {
        let entries = match node_fs::readdir(&folder.dir) {
            Ok(entries) => entries,
            Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
        };
        entries
            .into_iter()
            .filter(|n| n.ends_with(".jsonl"))
            .all(|name| {
                let path = Path::new(&folder.dir).join(&name);
                let small =
                    std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() < READABLE);
                small && std::fs::File::open(&path).is_ok() && names.insert(name)
            })
    })
}

/// [`remove`], with the pictures on a thread of their own.
pub fn remove_all(session_id: &str, dir: Option<&str>) {
    for pictures in remove(session_id, dir) {
        std::thread::spawn(move || {
            if let Err(e) = remove_pictures(&pictures) {
                tracing::warn!(target: API, "[chat-data] pictures: {e:#}");
            }
        });
    }
}
