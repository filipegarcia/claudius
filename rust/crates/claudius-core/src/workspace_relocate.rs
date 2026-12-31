//! `lib/server/workspace-relocate.ts`: carrying a workspace's sessions along
//! when its root folder moves (Workspace settings → Root folder; G09).
//!
//! Everything Claudius keeps about a root's sessions sits in
//! `homedir()/.claude/projects/<encodeProjectDir(root)>/` (the home dir, not
//! the CLI's config dir): `<id>.jsonl` transcripts, `<id>/` sidecars,
//! `assets/` and the per-workspace `.claudius.db`.
//! [`relocate_workspace_sessions`] moves them to the new root's folder:
//!
//! * each `<uuid>.jsonl` (case-insensitive) in `readdir` order: refused when
//!   the name already exists there (`lstat`), else `rename`d, its sidecar
//!   (any entry named `<id>`) moved after it, and the SDK's
//!   `{"type":"relocated",…}` stamp appended on a line of its own. A failure
//!   is reported per session (`failed`), and whatever already moved stays
//!   moved;
//! * then `assets/`. A directory that exists on both sides (a sidecar or
//!   `assets/`) is merged with Node's `fs.cp(…, {recursive, force: false,
//!   errorOnExist: false})` (existing files win; its `SystemError` wording
//!   included, ported here) and the source removed with `fs.rm(…,
//!   {recursive, force})` (Node's rimraf, [`node_fs::rm_recursive`]);
//! * then the database: the source is migrated, attached to the destination
//!   and copied in with `INSERT OR IGNORE` over the column intersection (a
//!   lone `INTEGER` primary key left out), every `cwd` column re-keyed, in
//!   one transaction with deferred foreign keys; the old file (and its
//!   `-wal` / `-shm`) is unlinked only when that commits. An assets or
//!   database failure lands in `dataError`;
//! * last, the emptied old folder is `rmdir`ed (anything left keeps it).
//!
//! Two roots that encode to the same folder (`/a/b-c`, `/a/b/c`) only get
//! the stamps and the re-key. Errors read as the TS ones: Node's fs messages
//! ([`node_fs::FsError`]), better-sqlite3's (`db::sqlite_message`), and the
//! `PathInjectionError`s of the containment checks, which sit right above
//! their fs calls where the TS has them (`startsWith(base + sep)` on
//! `path.resolve`d paths). Replayed against the TS in
//! `tests/workspace_relocate_golden.rs` and, through the route,
//! `claudius-server/tests/workspace_relocate.rs`.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Write};
use std::sync::atomic::{AtomicU8, Ordering};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, params_from_iter};
use serde_json::{Map, Value, json};

use crate::asset_list::Cell;
pub use crate::auto_memory::Thrown;
use crate::db::{self, Mode};
use crate::node_fs::{self, FsError};
use crate::same_folder::same_entry;
use crate::session_history;
use crate::sessions_list::{self, ListEnv};
use crate::sql_text::JsText;
use crate::{js_num, js_string, node_path, paths};

const DB_FILE: &str = ".claudius.db";
/// The CLI's auto memory of a project.
const MEMORY: &str = "memory";

/// The SDK reads the `relocated` stamp from this much of the transcript tail.
const TAIL_BYTES: u64 = 64 * 1024;

/// What a relocation did (`RelocateResult`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelocateResult {
    /// Transcripts moved into the new folder (and stamped).
    pub moved: u64,
    /// CC 2.1.352 parity — transcripts in the old project dir that belong to a
    /// similar-path sibling project (`my_app` when moving `my-app`), left there.
    pub skipped: u64,
    /// `(sessionId, error)` per transcript that didn't make it.
    pub failed: Vec<(String, String)>,
    /// Moving the assets or merging the database failed.
    pub data_error: Option<String>,
}

impl RelocateResult {
    /// Adds to `dataError`.
    pub fn note(&mut self, problem: String) {
        self.data_error = Some(match self.data_error.take() {
            Some(prev) => format!("{prev}; {problem}"),
            None => problem,
        });
    }

    /// The TS object, in its key order: `{moved, skipped, failed, dataError?}`.
    pub fn to_json(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("moved".into(), json!(self.moved));
        m.insert("skipped".into(), json!(self.skipped));
        m.insert(
            "failed".into(),
            Value::Array(
                self.failed
                    .iter()
                    .map(|(id, error)| json!({"sessionId": id, "error": error}))
                    .collect(),
            ),
        );
        if let Some(e) = &self.data_error {
            m.insert("dataError".into(), json!(e));
        }
        m
    }
}

/// A member of `listWorkspaceSessionIds`'s `Set`: a transcript name, or a
/// `sessions.id` cell as better-sqlite3 hands it to JS. Strings and numbers
/// dedupe by value (SameValueZero), `null` once; every BLOB is a new
/// `Buffer`, so it never dedupes.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionKey {
    Str(String),
    Num(f64),
    Null,
    Blob(Vec<u8>),
}

impl SessionKey {
    /// `JSON.stringify` of the value (a `Buffer` as `{type, data}`).
    pub fn to_json(&self) -> Value {
        match self {
            SessionKey::Str(s) => json!(s),
            SessionKey::Num(n) => js_num(*n),
            SessionKey::Null => Value::Null,
            SessionKey::Blob(b) => json!({"type": "Buffer", "data": b}),
        }
    }

    fn of(cell: ValueRef) -> SessionKey {
        match cell {
            ValueRef::Null => SessionKey::Null,
            // better-sqlite3 reads every number as a JS double.
            ValueRef::Integer(i) => SessionKey::Num(i as f64),
            ValueRef::Real(f) => SessionKey::Num(f),
            ValueRef::Text(t) => SessionKey::Str(String::from_utf8_lossy(t).into_owned()),
            ValueRef::Blob(b) => SessionKey::Blob(b.to_vec()),
        }
    }
}

/// `Set.prototype.has`: a `Buffer` is a fresh object every read, so it is
/// never already in the set.
fn has(ids: &[SessionKey], key: &SessionKey) -> bool {
    match key {
        SessionKey::Blob(_) => false,
        SessionKey::Num(n) => ids
            .iter()
            .any(|k| matches!(k, SessionKey::Num(m) if m == n || (m.is_nan() && n.is_nan()))),
        _ => ids.contains(key),
    }
}

/// `Set.prototype.add`.
fn add(ids: &mut Vec<SessionKey>, key: SessionKey) {
    if !has(ids, &key) {
        ids.push(key);
    }
}

/// `projectsBase()`: `resolve(homedir(), ".claude", "projects")`.
pub fn projects_base() -> String {
    let home = paths::home_dir();
    node_path::resolve(&[&home.to_string_lossy(), ".claude", "projects"])
}

/// `SESSION_JSONL_RE` (`/^([0-9a-f]{8}-…-[0-9a-f]{12})\.jsonl$/i`): the id
/// (as written) of a transcript name.
pub fn session_id_of(name: &str) -> Option<&str> {
    let b = name.as_bytes();
    if b.len() != 42 || !b[36..].eq_ignore_ascii_case(b".jsonl") {
        return None;
    }
    let shape_ok = b[..36].iter().enumerate().all(|(i, c)| match i {
        8 | 13 | 18 | 23 => *c == b'-',
        _ => c.is_ascii_hexdigit(),
    });
    shape_ok.then(|| &name[..36])
}

fn is_enoent(e: &io::Error) -> bool {
    node_fs::code(e).as_deref() == Some("ENOENT")
}

/// Platform override for case-insensitive path matching in tests
/// (`__setRelocatePlatformForTest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelocatePlatform {
    Darwin,
    Win32,
    Linux,
}

static PLATFORM_OVERRIDE: AtomicU8 = AtomicU8::new(0);

/// Override the platform used to decide case-insensitive path ownership
/// (`None` restores the native platform).
pub fn set_relocate_platform_for_test(platform: Option<RelocatePlatform>) {
    let v = match platform {
        None => 0,
        Some(RelocatePlatform::Darwin) => 1,
        Some(RelocatePlatform::Win32) => 2,
        Some(RelocatePlatform::Linux) => 3,
    };
    PLATFORM_OVERRIDE.store(v, Ordering::Relaxed);
}

fn case_insensitive_paths() -> bool {
    match PLATFORM_OVERRIDE.load(Ordering::Relaxed) {
        1 | 2 => true,
        3 => false,
        _ => cfg!(any(target_os = "macos", target_os = "windows")),
    }
}

/// Whether two recorded roots name the same folder ([`crate::same_folder`]).
fn same_root(a: &str, b: &str) -> bool {
    crate::same_folder::same_folder_with(a, b, case_insensitive_paths())
}

/// CC 2.1.352 parity — the root a transcript belongs to, as the SDK sees it:
/// the last `{"type":"relocated"}` stamp in the tail wins, otherwise the first
/// line that records a `cwd`. `None` when nothing is recorded.
fn recorded_transcript_cwd(base: &str, file: &str) -> Result<Option<String>, Thrown> {
    if !file.starts_with(&format!("{base}/")) {
        return Err(Thrown::PathInjection("transcript escapes base".into()));
    }
    if let Some(stamped) = tail_relocated_cwd(base, file)? {
        return Ok(Some(stamped));
    }
    head_cwd(base, file)
}

fn tail_relocated_cwd(base: &str, file: &str) -> Result<Option<String>, Thrown> {
    if !file.starts_with(&format!("{base}/")) {
        return Err(Thrown::PathInjection("transcript escapes base".into()));
    }
    let fh = std::fs::File::open(file).map_err(|e| FsError::new(&e, "open", Some(file), None))?;
    let size = fh
        .metadata()
        .map_err(|e| FsError::new(&e, "fstat", None, None))?
        .len();
    let offset = size.saturating_sub(TAIL_BYTES);
    let want = (size - offset) as usize;
    let mut buf = vec![0u8; want];
    let mut read_total = 0;
    while read_total < want {
        let n = read_at(&fh, &mut buf[read_total..], offset + read_total as u64)
            .map_err(|e| FsError::new(&e, "read", None, None))?;
        if n == 0 {
            break;
        }
        read_total += n;
    }
    buf.truncate(read_total);
    // Mid-file start: drop the partial first line (also avoids decoding a
    // split multibyte character).
    let slice = if offset > 0 {
        match buf.iter().position(|&b| b == b'\n') {
            Some(nl) => &buf[nl + 1..],
            None => &[][..],
        }
    } else {
        &buf[..]
    };
    let text = String::from_utf8_lossy(slice);
    for line in text.split('\n').rev() {
        if !line.contains("\"relocated\"") {
            continue;
        }
        if let Ok(Value::Object(e)) = js_string::read(line).map(|r| r.value)
            && e.get("type").and_then(Value::as_str) == Some("relocated")
            && let Some(cwd) = e.get("relocatedCwd").and_then(Value::as_str)
        {
            return Ok(Some(cwd.to_owned()));
        }
    }
    Ok(None)
}

fn head_cwd(base: &str, file: &str) -> Result<Option<String>, Thrown> {
    if !file.starts_with(&format!("{base}/")) {
        return Err(Thrown::PathInjection("transcript escapes base".into()));
    }
    let fh = std::fs::File::open(file).map_err(|e| FsError::new(&e, "open", Some(file), None))?;
    let mut reader = BufReader::new(fh);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        let n = reader
            .read_until(b'\n', &mut raw)
            .map_err(|e| FsError::new(&e, "read", None, None))?;
        if n == 0 {
            break;
        }
        while matches!(raw.last(), Some(b'\n' | b'\r')) {
            raw.pop();
        }
        let line = String::from_utf8_lossy(&raw);
        if !line.contains("\"cwd\"") {
            continue;
        }
        if let Ok(Value::Object(e)) = js_string::read(&line).map(|r| r.value)
            && let Some(cwd) = e.get("cwd").and_then(Value::as_str)
        {
            return Ok(Some(cwd.to_owned()));
        }
    }
    Ok(None)
}

/// CC 2.1.352 parity — whether the transcript at `file` belongs to `root`
/// rather than to another project whose path encodes to the same dir. When
/// the transcript records no cwd, `fallback_cwd` (the session's `sessions.cwd`
/// row, if any) decides; with neither it counts as ours (the pre-fix
/// behaviour).
fn transcript_belongs_to(
    base: &str,
    file: &str,
    root: &str,
    fallback_cwd: Option<&str>,
) -> Result<bool, Thrown> {
    let cwd = recorded_transcript_cwd(base, file)?.or_else(|| fallback_cwd.map(str::to_owned));
    Ok(match cwd {
        None => true,
        Some(c) => same_root(&c, root),
    })
}

/// `sessions.id → cwd` from a workspace DB (empty for a pre-v2 DB).
fn session_cwds(conn: &Connection) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(mut st) = conn.prepare("SELECT id, cwd FROM sessions") else {
        return out;
    };
    let Ok(mut rows) = st.query([]) else {
        return out;
    };
    while let Ok(Some(r)) = rows.next() {
        if let (Ok(ValueRef::Text(id)), Ok(ValueRef::Text(cwd))) = (r.get_ref(0), r.get_ref(1)) {
            out.insert(
                String::from_utf8_lossy(id).into_owned(),
                String::from_utf8_lossy(cwd).into_owned(),
            );
        }
    }
    out
}

/// CC 2.1.352 parity — classify every distinct `cwd` recorded in the DB
/// against `root`:
///   - `aliases`: other spellings of `root` itself (a case-only difference on
///     macOS / Windows, a symlink) — their rows are ours
///   - `similar`: a sibling root that encodes to the same project dir but is
///     a different folder (`my_app` next to `my-app`). Catches siblings that
///     only have DB state (a DB-only session, a commit draft) and no
///     transcript on disk.
fn classify_db_cwds(conn: &Connection, root: &str) -> rusqlite::Result<(Vec<String>, bool)> {
    let encoded = paths::encode_project_dir(root);
    let ci = case_insensitive_paths();
    let encoded_lower = ci.then(|| encoded.to_lowercase());
    let same_encoding = |cwd: &str| {
        let e = paths::encode_project_dir(cwd);
        match &encoded_lower {
            Some(el) => e.to_lowercase() == *el,
            None => e == encoded,
        }
    };
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut cwds = Vec::new();
    let mut seen = HashSet::new();
    let root_param = JsText::new(root);
    for name in tables {
        let has_cwd = conn
            .prepare("SELECT 1 FROM pragma_table_info(?, 'main') WHERE name = 'cwd'")?
            .exists([&name])?;
        if !has_cwd {
            continue;
        }
        let t = quote_ident(&name);
        let mut st = conn.prepare(&format!(
            "SELECT DISTINCT cwd FROM {t} WHERE cwd IS NOT NULL AND cwd <> ?"
        ))?;
        let mut rows = st.query([&root_param])?;
        while let Some(r) = rows.next()? {
            if let ValueRef::Text(b) = r.get_ref(0)? {
                let s = String::from_utf8_lossy(b).into_owned();
                if seen.insert(s.clone()) {
                    cwds.push(s);
                }
            }
        }
    }
    let mut aliases = Vec::new();
    let mut similar = false;
    for cwd in cwds {
        if !same_encoding(&cwd) {
            continue;
        }
        if same_root(&cwd, root) {
            aliases.push(cwd);
        } else {
            similar = true;
        }
    }
    Ok((aliases, similar))
}

/// The path the SDK names `root`'s folder by.
fn real_path(root: &str) -> String {
    sessions_list::resolved(&js_string::lossy(root))
}

/// A folder with transcripts of a root.
struct Folder {
    /// The `projects` folder it is in.
    base: String,
    dir: String,
    /// What it holds; nothing when it isn't there.
    names: Vec<String>,
}

/// Where `root`'s transcripts can be, each folder once: first Claudius's own
/// (`encodeProjectDir`, the only one the TS looks in), then those the SDK
/// uses, which go by the real path, composed, and cut a long name (GF953).
/// One that can't be read is an error: its chats would be left behind
/// unnoticed (GF1023).
fn transcript_folders(root: &str) -> Result<Vec<Folder>, Thrown> {
    let base = projects_base();
    let own = node_path::resolve(&[&base, &paths::encode_project_dir(root)]);
    if !own.starts_with(&format!("{base}/")) {
        return Err(Thrown::PathInjection("project dir escapes base".into()));
    }
    let mut found = vec![(base.clone(), own)];
    let sdk = ListEnv::from_process();
    let sdk_base = node_path::resolve(&[&sdk.projects.to_string_lossy()]);
    let real = real_path(root);
    for base in [base, sdk_base] {
        let env = ListEnv {
            projects: base.clone().into(),
            ..sdk.clone()
        };
        // The first by name too: `project_dirs` leaves out what it can't read.
        let mut dirs = vec![env.dir_for(&real)];
        dirs.extend(sessions_list::project_dirs(&real, &env));
        for dir in dirs {
            let dir = node_path::resolve(&[&dir.to_string_lossy()]);
            if !found.iter().any(|(_, d)| *d == dir || same_entry(d, &dir)) {
                found.push((base.clone(), dir));
            }
        }
    }
    let mut out = Vec::with_capacity(found.len());
    for (i, (base, dir)) in found.into_iter().enumerate() {
        if !dir.starts_with(&format!("{base}/")) {
            continue;
        }
        let names = match node_fs::readdir(&dir) {
            Ok(names) => names,
            Err(e) if is_enoent(&e) && i == 0 => vec![],
            Err(e) if is_enoent(&e) => continue,
            Err(e) => return Err(FsError::new(&e, "scandir", Some(&dir), None).into()),
        };
        out.push(Folder { base, dir, names });
    }
    Ok(out)
}

/// Chats of `root` in Claudius's own folder for it, where the SDK doesn't
/// look, go to where it does: a move by the TS app or an older version put
/// them there (GF953). Returns how many.
pub fn gather_misplaced(root: &str) -> Result<usize, Thrown> {
    let base = projects_base();
    let inside = format!("{base}/");
    let own = node_path::resolve(&[&base, &paths::encode_project_dir(root)]);
    let name = ListEnv::from_process().name_for(&real_path(root));
    let to = node_path::resolve(&[&base, &name]);
    if !own.starts_with(&inside) || !to.starts_with(&inside) || own == to {
        return Ok(0);
    }
    if same_entry(&own, &to) {
        return Ok(0);
    }
    let mut moved = 0;
    for name in node_fs::readdir(&own).unwrap_or_default() {
        let Some(id) = session_id_of(&name) else {
            continue;
        };
        let src = node_path::resolve(&[&own, &name]);
        let dst = node_path::resolve(&[&to, &name]);
        if !src.starts_with(&inside) || !dst.starts_with(&inside) || path_exists(&dst)? {
            continue;
        }
        let cwd = recorded_transcript_cwd(&base, &src).unwrap_or_default();
        if !cwd.is_some_and(|c| same_root(&c, root)) {
            continue;
        }
        node_fs::mkdir_recursive(&to, 0o777)?;
        // The sidecar first: only a transcript still here is looked at again.
        let sidecar = node_path::resolve(&[&own, id]);
        if path_exists(&sidecar)? {
            move_dir_merging(&base, &sidecar, &node_path::resolve(&[&to, id]))?;
        }
        node_fs::rename(&src, &dst)?;
        moved += 1;
    }
    Ok(moved)
}

/// Chats of `root` that a move which was stopped half way left something of
/// here (GF741): `root`'s database has rows of theirs, and their transcripts
/// are in another folder.
pub fn half_moved(root: &str) -> Vec<String> {
    let Ok(db) = db::open_db(root, Mode::ReadOnly) else {
        return vec![];
    };
    let ids = db.with(|conn| {
        let tables: Vec<String> = conn
            .prepare(
                "SELECT m.name FROM sqlite_master m, pragma_table_info(m.name) c
                 WHERE m.type = 'table' AND c.name = 'session_id'",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut ids = std::collections::BTreeSet::new();
        for t in tables {
            let t = quote_ident(&t);
            let mut st = conn.prepare(&format!("SELECT DISTINCT session_id FROM {t}"))?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                if let ValueRef::Text(id) = r.get_ref(0)? {
                    ids.insert(String::from_utf8_lossy(id).into_owned());
                }
            }
        }
        Ok(ids)
    });
    let here = transcript_folders(root).unwrap_or_default();
    let env = ListEnv::from_process();
    ids.unwrap_or_default()
        .into_iter()
        .filter(|id| {
            let name = format!("{id}.jsonl");
            crate::is_uuid(id)
                && !here.iter().any(|f| f.names.contains(&name))
                && crate::session_file::find(id, None, &env).is_some()
        })
        .collect()
}

/// `listWorkspaceSessionIds(root, opts)`: every transcript id in the root's
/// folder, then the `sessions` rows recorded for the root (read-only; a
/// database that can't be opened, has no such table or no `title` column
/// adds nothing). A missing folder is empty; any other `readdir` failure
/// throws.
///
/// CC 2.1.352 parity — transcripts belonging to a similar-path sibling
/// project (`my_app` when counting `my-app`) are skipped; unreadable ones
/// count as ours.
///
/// With `is_live` (CC 2.1.309, the move-sessions preview) a row is counted
/// only when history shows it
/// ([`session_history::is_history_worthy_db_row`]); without it every row
/// counts, as the move carries the whole database anyway. Like the TS, a
/// row whose title has no `trim` (a number, a BLOB) ends the row loop
/// inside the same `catch` a pre-v2 database lands in, so the rows already
/// added stay.
pub fn list_workspace_session_ids(
    root: &str,
    is_live: Option<&dyn Fn(&str) -> bool>,
) -> Result<Vec<SessionKey>, Thrown> {
    let folders = transcript_folders(root)?;
    let names = &folders[0].names;
    let db = if names.iter().any(|n| n == DB_FILE) {
        db::open_db(root, Mode::ReadOnly).ok()
    } else {
        None
    };
    let db_cwds = db
        .as_ref()
        .and_then(|d| d.with(|conn| Ok(session_cwds(conn))).ok())
        .unwrap_or_default();
    let mut ids = Vec::new();
    for folder in &folders {
        let inside = format!("{}/", folder.base);
        for name in &folder.names {
            let Some(id) = session_id_of(name) else {
                continue;
            };
            let file = node_path::resolve(&[&folder.dir, name]);
            if !file.starts_with(&inside) {
                continue;
            }
            let fallback = db_cwds.get(id).map(String::as_str);
            if transcript_belongs_to(&folder.base, &file, root, fallback).unwrap_or(true) {
                add(&mut ids, SessionKey::Str(id.to_owned()));
            }
        }
    }
    if let Some(db) = db {
        let rows = db.with(|conn| {
            let (aliases, _) = classify_db_cwds(conn, root)?;
            let mut owned = Vec::with_capacity(1 + aliases.len());
            owned.push(root.to_owned());
            owned.extend(aliases);
            let placeholders = vec!["?"; owned.len()].join(", ");
            let mut st = conn.prepare(&format!(
                "SELECT id, title FROM sessions WHERE cwd IN ({placeholders})"
            ))?;
            let mut rows = st.query(params_from_iter(owned.iter().map(JsText::new)))?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push((SessionKey::of(r.get_ref(0)?), Cell::read(r.get_ref(1)?)));
            }
            Ok(out)
        });
        // A pre-v2 database without the table (or without `title`): the
        // transcripts are the set.
        for (key, title) in rows.unwrap_or_default() {
            if has(&ids, &key) {
                continue;
            }
            if let Some(is_live) = is_live {
                let live = || match &key {
                    SessionKey::Str(s) => is_live(s),
                    _ => false,
                };
                match session_history::is_history_worthy_db_row(
                    session_history::title_of(&title),
                    live,
                ) {
                    Ok(true) => {}
                    // The `TypeError` lands in the same `catch`: the rows
                    // read so far stay, the rest are dropped.
                    Err(_) => break,
                    Ok(false) => continue,
                }
            }
            add(&mut ids, key);
        }
    }
    Ok(ids)
}

/// `relocateWorkspaceSessions(fromRoot, toRoot)`. Callers stop the live
/// sessions in `from_root` first. Throws only before anything moved: a
/// root whose folder would be the projects dir itself (`""`), or a failed
/// `readdir` / `mkdir` of the folders.
pub fn relocate_workspace_sessions(
    from_root: &str,
    to_root: &str,
) -> Result<RelocateResult, Thrown> {
    let mut result = RelocateResult::default();
    if from_root == to_root {
        return Ok(result);
    }
    let base = projects_base();
    let inside = format!("{base}/");
    let to_dir = node_path::resolve(&[&base, &paths::encode_project_dir(to_root)]);
    if !to_dir.starts_with(&inside) {
        return Err(Thrown::PathInjection("project dir escapes base".into()));
    }
    let mut folders = transcript_folders(from_root)?;
    let from_dir = folders[0].dir.clone();
    if !path_exists(&from_dir)? {
        folders.remove(0);
        if folders.is_empty() {
            return Ok(result);
        }
    }
    // Also when only the letter case differs, on a disk that ignores it: what
    // is there stays, and is not removed as a leftover (GF250).
    let same_dir = from_dir == to_dir || same_entry(&from_dir, &to_dir);
    if !same_dir {
        node_fs::mkdir_recursive(&to_dir, 0o777)?;
    }
    // Claudius's own data goes to `to_dir`, where the TS app looks for it, and
    // the transcripts to where the SDK does (GF953).
    let sdk_name = ListEnv::from_process().name_for(&real_path(to_root));
    let mut routes = Vec::with_capacity(folders.len());
    for folder in folders {
        let to = node_path::resolve(&[&folder.base, &sdk_name]);
        if !to.starts_with(&format!("{}/", folder.base)) {
            return Err(Thrown::PathInjection("project dir escapes base".into()));
        }
        let same = folder.dir == to || same_entry(&folder.dir, &to);
        let moves = |n: &String| session_id_of(n).is_some() || n == MEMORY;
        if !same && folder.names.iter().any(moves) {
            node_fs::mkdir_recursive(&to, 0o777)?;
        }
        routes.push(Route { folder, to, same });
    }
    let names: Vec<String> = routes
        .iter()
        .find(|r| r.folder.dir == from_dir)
        .map(|r| r.folder.names.clone())
        .unwrap_or_default();

    // CC 2.1.352 parity — read the source DB up front: `sessions.cwd` is the
    // fallback owner for a transcript that records no cwd, and rows recorded
    // for a similar-path sibling make the DB (and assets) shared. A DB we
    // can't read here surfaces as a dataError from the merge below.
    let mut db_cwds = HashMap::new();
    let mut db_aliases = Vec::new();
    let mut similar_rows = false;
    if names.iter().any(|n| n == DB_FILE) {
        db::close_db(from_root);
        if let Ok(src_db) = db::open_db(from_root, Mode::ReadWrite) {
            let _ = src_db.with(|conn| {
                db_cwds = session_cwds(conn);
                if let Ok((aliases, similar)) = classify_db_cwds(conn, from_root) {
                    db_aliases = aliases;
                    similar_rows = similar;
                }
                Ok(())
            });
        }
        db::close_db(from_root);
    }

    // CC 2.1.352 parity — transcripts of a similar-path sibling project that
    // share this encoded dir (`my_app` when moving `my-app`) are left alone:
    // not moved, not stamped, and they keep the shared DB/assets in place.
    let mut owned = Vec::new();
    let mut half_moved = Vec::new();
    let mut shared = similar_rows;
    for route in &routes {
        let inside = format!("{}/", route.folder.base);
        for name in &route.folder.names {
            let Some(session_id) = session_id_of(name) else {
                continue;
            };
            let src = node_path::resolve(&[&route.folder.dir, name]);
            let dst = node_path::resolve(&[&route.to, name]);
            if !src.starts_with(&inside) || !dst.starts_with(&inside) {
                continue;
            }
            // Unreadable → treat as ours (the pre-fix behaviour).
            let fallback = db_cwds.get(session_id).map(String::as_str);
            let belongs = transcript_belongs_to(&route.folder.base, &src, from_root, fallback)
                .unwrap_or(true);
            if !belongs {
                result.skipped += 1;
                shared |= route.folder.dir == from_dir;
                continue;
            }
            owned.push((route, session_id.to_owned(), src, dst));
        }
        if !route.same {
            half_moved.extend(unfinished(route, from_root, to_root).map(|id| (route, id)));
        }
    }

    let mut moved_ids = Vec::new();
    let mut excluded_ids = Vec::new();
    for (route, session_id, src, dst) in owned {
        let inside = format!("{}/", route.folder.base);
        if !src.starts_with(&inside) || !dst.starts_with(&inside) {
            continue;
        }
        // Whether the transcript now lives in the new folder — its DB rows
        // follow it there even if stamping then fails.
        let mut landed = route.same;
        claudius_agent::folder::test_hang(src.as_ref());
        let moved = (|| -> Result<(), Thrown> {
            if !route.same {
                if path_exists(&dst)? {
                    return Err(Thrown::Fs(FsError {
                        code: None,
                        message: "a transcript with this id already exists in the new folder"
                            .into(),
                    }));
                }
                node_fs::rename(&src, &dst)?;
                landed = true;
            }
            finish_transcript(route, &session_id, &dst, to_root)
        })();
        match moved {
            Ok(()) => result.moved += 1,
            Err(e) => result
                .failed
                .push((session_id.clone(), e.message().to_owned())),
        }
        if landed {
            moved_ids.push(session_id);
        } else {
            excluded_ids.push(session_id);
        }
    }
    // What a move that was stopped had renamed, and nothing after (GF741).
    for (route, id) in half_moved {
        let dst = node_path::resolve(&[&route.to, &format!("{id}.jsonl")]);
        match finish_transcript(route, &id, &dst, to_root) {
            Ok(()) => result.moved += 1,
            Err(e) => result.failed.push((id.clone(), e.message().to_owned())),
        }
        moved_ids.push(id);
    }

    // The CLI's memory of the project; what the new folder has stays (GF500).
    for route in &routes {
        if route.same || !route.folder.names.iter().any(|n| n == MEMORY) {
            continue;
        }
        let src = node_path::resolve(&[&route.folder.dir, MEMORY]);
        let dst = node_path::resolve(&[&route.to, MEMORY]);
        let moved = match path_exists(&dst) {
            Ok(false) if !shared => move_dir_merging(&route.folder.base, &src, &dst),
            _ => copy_dir_merging(&route.folder.base, &src, &dst),
        };
        if let Err(e) = moved {
            result.note(format!("memory: {}", e.message()));
        }
    }

    if !same_dir && names.iter().any(|n| n == "assets") {
        let src_assets = node_path::resolve(&[&from_dir, "assets"]);
        let dst_assets = node_path::resolve(&[&to_dir, "assets"]);
        let moved = if shared {
            // CC 2.1.352 parity — the sibling's sessions may reference the same
            // content-addressed files; copy rather than move when they share.
            copy_dir_merging(&base, &src_assets, &dst_assets)
        } else {
            move_dir_merging(&base, &src_assets, &dst_assets)
        };
        if let Err(e) = moved {
            // The sessions are fine; their images stay behind.
            result.note(format!("assets: {}", e.message()));
        }
    }

    if names.iter().any(|n| n == DB_FILE) {
        let merged = if same_dir {
            rekey_in_place(from_root, to_root)
        } else {
            // CC 2.1.352 parity — a DB shared with a sibling is copied row by
            // row (only fromRoot's rows) and never unlinked.
            merge_db(
                from_root,
                to_root,
                &node_path::resolve(&[&from_dir, DB_FILE]),
                shared.then_some(SharedMerge {
                    moved_ids,
                    excluded_ids,
                    aliases: db_aliases,
                }),
            )
        };
        if let Err(msg) = merged {
            result.note(format!("database: {msg}"));
        }
    }

    // Tidy up an emptied folder; anything left in it (memory, failed
    // transcripts) keeps it, since `rmdir` refuses a non-empty one.
    // CC 2.1.352 parity — and never when a sibling's transcripts remain.
    if !shared {
        for route in &routes {
            let own = route.folder.dir == from_dir;
            if if own { !same_dir } else { !route.same } {
                let _ = std::fs::remove_dir(&route.folder.dir);
            }
        }
    }
    Ok(result)
}

/// A folder with transcripts, and the one they go to.
struct Route {
    folder: Folder,
    to: String,
    /// They are the same.
    same: bool,
}

/// What follows a transcript's rename: its sidecar, then the stamp.
fn finish_transcript(
    route: &Route,
    session_id: &str,
    file: &str,
    to_root: &str,
) -> Result<(), Thrown> {
    let base = &route.folder.base;
    if !route.same {
        let src = node_path::resolve(&[&route.folder.dir, session_id]);
        if path_exists(&src)? {
            move_dir_merging(base, &src, &node_path::resolve(&[&route.to, session_id]))?;
        }
    }
    append_relocated_stamp(base, file, session_id, to_root)
}

/// The transcripts in the new folder that a stopped move left without their
/// stamp: they still name the old root, and aren't in its folder.
fn unfinished<'a>(
    route: &'a Route,
    from_root: &'a str,
    to_root: &'a str,
) -> impl Iterator<Item = String> + 'a {
    let names = node_fs::readdir(&route.to).unwrap_or_default();
    names.into_iter().filter_map(move |name| {
        let id = session_id_of(&name)?;
        let file = node_path::resolve(&[&route.to, &name]);
        if route.folder.names.contains(&name)
            || !file.starts_with(&format!("{}/", route.folder.base))
        {
            return None;
        }
        let cwd = recorded_transcript_cwd(&route.folder.base, &file).ok()??;
        (same_root(&cwd, from_root) && !same_root(&cwd, to_root)).then(|| id.to_owned())
    })
}

/// `pathExists`: `lstat`; only `ENOENT` is "no".
fn path_exists(p: &str) -> Result<bool, FsError> {
    match std::fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if is_enoent(&e) => Ok(false),
        Err(e) => Err(FsError::new(&e, "lstat", Some(p), None)),
    }
}

/// `moveDirMerging(src, dst)`: `rename` when `dst` is free, else copy into
/// it (what's there wins) and remove `src`.
fn move_dir_merging(base: &str, src: &str, dst: &str) -> Result<(), Thrown> {
    if !dst.starts_with(&format!("{base}/")) {
        return Err(Thrown::PathInjection("destination escapes base".into()));
    }
    // One folder under two names: it is where it goes.
    if same_entry(src, dst) {
        return Ok(());
    }
    if !path_exists(dst)? {
        node_fs::rename(src, dst)?;
        return Ok(());
    }
    cp::cp(src, dst)?;
    node_fs::rm_recursive(src, true)?;
    Ok(())
}

/// CC 2.1.352 parity — copy a directory into the destination, leaving the
/// source intact. Used for the content-addressed `assets/` store when another
/// project's transcripts share the source dir and may still reference it.
fn copy_dir_merging(base: &str, src: &str, dst: &str) -> Result<(), Thrown> {
    if !dst.starts_with(&format!("{base}/")) {
        return Err(Thrown::PathInjection("destination escapes base".into()));
    }
    cp::cp(src, dst)?;
    Ok(())
}

/// `appendRelocatedStamp(file, sessionId, toRoot)`: the SDK's `relocated`
/// entry, on a line of its own.
fn append_relocated_stamp(
    base: &str,
    file: &str,
    session_id: &str,
    to_root: &str,
) -> Result<(), Thrown> {
    if !file.starts_with(&format!("{base}/")) {
        return Err(Thrown::PathInjection("transcript escapes base".into()));
    }
    let mut prefix = "";
    {
        let fh =
            std::fs::File::open(file).map_err(|e| FsError::new(&e, "open", Some(file), None))?;
        let size = fh
            .metadata()
            .map_err(|e| FsError::new(&e, "fstat", None, None))?
            .len();
        if size > 0 {
            // `Buffer.alloc(1)`: a short read leaves the zero byte.
            let mut last = [0u8; 1];
            read_at(&fh, &mut last, size - 1).map_err(|e| FsError::new(&e, "read", None, None))?;
            if last[0] != b'\n' {
                prefix = "\n";
            }
        }
    }
    let line = js_string::stringify(
        &json!({"type": "relocated", "sessionId": session_id, "relocatedCwd": to_root}),
    );
    let mut o = std::fs::OpenOptions::new();
    o.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o666);
    let mut f = o
        .open(file)
        .map_err(|e| FsError::new(&e, "open", Some(file), None))?;
    f.write_all(format!("{prefix}{line}\n").as_bytes())
        .map_err(|e| FsError::new(&e, "write", None, None))?;
    Ok(())
}

#[cfg(unix)]
fn read_at(f: &std::fs::File, buf: &mut [u8], pos: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, buf, pos)
}

#[cfg(not(unix))]
fn read_at(mut f: &std::fs::File, buf: &mut [u8], pos: u64) -> io::Result<usize> {
    use std::io::{Read, Seek, SeekFrom};
    f.seek(SeekFrom::Start(pos))?;
    f.read(buf)
}

/// `quoteIdent`.
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `rekeyCwdColumns`: every table of `main` with a `cwd` column moves its
/// `from_roots` rows to `to_root`; a key conflict keeps the row already
/// there.
fn rekey_cwd_columns(
    conn: &Connection,
    from_roots: &[String],
    to_root: &str,
) -> rusqlite::Result<()> {
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master
        WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let to = JsText::new(to_root);
    for name in tables {
        let has_cwd = conn
            .prepare("SELECT 1 FROM pragma_table_info(?, 'main') WHERE name = 'cwd'")?
            .exists([&name])?;
        if !has_cwd {
            continue;
        }
        let t = quote_ident(&name);
        for from_root in from_roots {
            let from = JsText::new(from_root);
            conn.execute(
                &format!("UPDATE OR IGNORE {t} SET cwd = ? WHERE cwd = ?"),
                (&to, &from),
            )?;
            conn.execute(&format!("DELETE FROM {t} WHERE cwd = ?"), [&from])?;
        }
    }
    Ok(())
}

/// Two roots in one folder: only the re-key, in a transaction.
fn rekey_in_place(from_root: &str, to_root: &str) -> Result<(), String> {
    let db = db::open_db(to_root, Mode::ReadWrite).map_err(|e| e.to_string())?;
    db.with_mut(|conn| {
        let tx = conn.transaction()?;
        rekey_cwd_columns(&tx, &[from_root.to_owned()], to_root)?;
        tx.commit()
    })
    .map_err(|e| db::sqlite_message(&e))
}

/// CC 2.1.352 parity — what a shared-DB merge needs to carry only `from_root`'s
/// rows. `None` = the DB is ours alone: blind merge + unlink (pre-fix path).
struct SharedMerge {
    /// Session ids whose transcript landed in the new project dir.
    moved_ids: Vec<String>,
    /// Session ids whose transcript stayed behind (move failed) — never carried.
    excluded_ids: Vec<String>,
    /// Other spellings of `from_root` recorded in the DB (case-only, symlink).
    aliases: Vec<String>,
}

/// `mergeDb(fromRoot, toRoot, fromDbFile, shared)`.
fn merge_db(
    from_root: &str,
    to_root: &str,
    from_db_file: &str,
    shared: Option<SharedMerge>,
) -> Result<(), String> {
    // The new folder's database is this one, whatever the two are called:
    // never remove it (GF250).
    if same_entry(from_db_file, &paths::db_path(to_root).to_string_lossy()) {
        db::close_db(from_root);
        return rekey_in_place(from_root, to_root);
    }
    // Bring the source schema up to date, then let go of it before its
    // file is deleted.
    db::close_db(from_root);
    db::open_db(from_root, Mode::ReadWrite).map_err(|e| e.to_string())?;
    db::close_db(from_root);

    let dst = db::open_db(to_root, Mode::ReadWrite).map_err(|e| e.to_string())?;
    dst.with_mut(|conn| {
        conn.execute(
            "ATTACH DATABASE ? AS reloc_src",
            [js_string::lossy(from_db_file).as_ref()],
        )?;
        let copied = copy_attached(conn, from_root, to_root, shared.as_ref());
        // `finally`: clean up temp tables and detach; its own failure wins.
        if shared.is_some() {
            conn.execute_batch(
                "DROP TABLE IF EXISTS temp.reloc_ids; DROP TABLE IF EXISTS temp.reloc_excluded;",
            )?;
        }
        conn.execute_batch("DETACH DATABASE reloc_src")?;
        copied
    })
    .map_err(|e| db::sqlite_message(&e))?;
    drop(dst);

    // CC 2.1.352 parity — a shared DB still holds the sibling's rows.
    if shared.is_some() {
        return Ok(());
    }
    for suffix in ["", "-wal", "-shm"] {
        let file = format!("{from_db_file}{suffix}");
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(e) if is_enoent(&e) => {}
            Err(e) => return Err(FsError::new(&e, "unlink", Some(&file), None).message),
        }
    }
    Ok(())
}

/// The transaction(s) in `mergeDb`: every `reloc_src` table this schema
/// knows, copied over the shared columns (the destination keeps its own
/// rows on a conflict and numbers a lone `INTEGER` primary key itself),
/// then the re-key. When `shared` is `Some`, only `from_root`'s rows move
/// (and workspace-wide state + referenced assets are copied and kept),
/// with source deletes running in a second transaction after the copy
/// commits.
fn copy_attached(
    conn: &mut Connection,
    from_root: &str,
    to_root: &str,
    shared: Option<&SharedMerge>,
) -> rusqlite::Result<()> {
    let mut source_deletes: Vec<(String, Vec<String>)> = Vec::new();
    {
        let tx = conn.transaction()?;
        // asset_uses → assets is a real foreign key: checked at COMMIT.
        tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        let mut owned_cwds = Vec::with_capacity(1 + shared.map_or(0, |s| s.aliases.len()));
        owned_cwds.push(from_root.to_owned());
        if let Some(sh) = shared {
            owned_cwds.extend(sh.aliases.iter().cloned());
        }
        let cwd_in = format!("cwd IN ({})", vec!["?"; owned_cwds.len()].join(", "));
        if let Some(sh) = shared {
            // Moved transcripts plus DB-only sessions recorded for fromRoot,
            // minus any whose transcript failed to move.
            tx.execute_batch(
                "CREATE TEMP TABLE IF NOT EXISTS reloc_ids (id TEXT PRIMARY KEY);
                 DELETE FROM temp.reloc_ids;",
            )?;
            {
                let mut ins = tx.prepare("INSERT OR IGNORE INTO temp.reloc_ids (id) VALUES (?)")?;
                for id in &sh.moved_ids {
                    ins.execute([JsText::new(id)])?;
                }
            }
            let has_sessions = tx
                .prepare(
                    "SELECT 1 FROM reloc_src.sqlite_master WHERE type = 'table' AND name = 'sessions'",
                )?
                .exists([])?;
            if has_sessions {
                tx.execute(
                    &format!(
                        "INSERT OR IGNORE INTO temp.reloc_ids (id) SELECT id FROM reloc_src.sessions WHERE {cwd_in}"
                    ),
                    params_from_iter(owned_cwds.iter().map(JsText::new)),
                )?;
            }
            // A failed transcript stays behind, so its rows do too — even ones
            // that would match by cwd (its own `sessions` row).
            tx.execute_batch(
                "CREATE TEMP TABLE IF NOT EXISTS reloc_excluded (id TEXT PRIMARY KEY);
                 DELETE FROM temp.reloc_excluded;",
            )?;
            {
                let mut ins =
                    tx.prepare("INSERT OR IGNORE INTO temp.reloc_excluded (id) VALUES (?)")?;
                for id in &sh.excluded_ids {
                    ins.execute([JsText::new(id)])?;
                }
            }
            tx.execute_batch(
                "DELETE FROM temp.reloc_ids WHERE id IN (SELECT id FROM temp.reloc_excluded)",
            )?;
        }
        let tables: Vec<String> = tx
            .prepare(
                "SELECT name FROM reloc_src.sqlite_master
                WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'schema_meta'",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let src_table_names: HashSet<String> = tables.iter().cloned().collect();
        for name in tables {
            let dst_cols: Vec<(String, String, i64)> = tx
                .prepare("SELECT name, type, pk FROM pragma_table_info(?, 'main')")?
                .query_map([&name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            if dst_cols.is_empty() {
                continue; // unknown to this schema
            }
            let src_cols: Vec<String> = tx
                .prepare("SELECT name FROM pragma_table_info(?, 'reloc_src')")?
                .query_map([&name], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let pk: Vec<&(String, String, i64)> = dst_cols.iter().filter(|c| c.2 > 0).collect();
            let rowid_alias = match pk.as_slice() {
                [only] if js_string::to_upper(&only.1) == "INTEGER" => Some(only.0.as_str()),
                _ => None,
            };
            let cols: Vec<String> = dst_cols
                .iter()
                .filter(|c| Some(c.0.as_str()) != rowid_alias && src_cols.contains(&c.0))
                .map(|c| quote_ident(&c.0))
                .collect();
            if cols.is_empty() {
                continue;
            }
            let list = cols.join(", ");
            let t = quote_ident(&name);
            if shared.is_none() {
                tx.execute_batch(&format!(
                    "INSERT OR IGNORE INTO main.{t} ({list}) SELECT {list} FROM reloc_src.{t}"
                ))?;
                continue;
            }
            // CC 2.1.352 parity — row-level copy.
            let has_session = src_cols.iter().any(|c| c == "session_id");
            let has_cwd = src_cols.iter().any(|c| c == "cwd");
            if has_session || has_cwd {
                let mut owned_conds = Vec::new();
                let mut ownerless_conds = Vec::new();
                let mut params: Vec<String> = Vec::new();
                if has_session {
                    owned_conds.push("session_id IN (SELECT id FROM temp.reloc_ids)".to_owned());
                    ownerless_conds.push("session_id IS NULL");
                }
                if has_cwd {
                    owned_conds.push(cwd_in.clone());
                    params.extend(owned_cwds.iter().cloned());
                    ownerless_conds.push("cwd IS NULL");
                }
                // The row's session: `session_id`, or the `sessions` row's own id.
                let session_key = if has_session {
                    Some("session_id")
                } else if name == "sessions" && src_cols.iter().any(|c| c == "id") {
                    Some("id")
                } else {
                    None
                };
                let where_clause = match session_key {
                    Some(sk) => format!(
                        "({}) AND ({sk} IS NULL OR {sk} NOT IN (SELECT id FROM temp.reloc_excluded))",
                        owned_conds.join(" OR ")
                    ),
                    None => owned_conds.join(" OR "),
                };
                tx.execute(
                    &format!(
                        "INSERT OR IGNORE INTO main.{t} ({list}) SELECT {list} FROM reloc_src.{t} WHERE {where_clause}"
                    ),
                    params_from_iter(params.iter().map(JsText::new)),
                )?;
                source_deletes.push((
                    format!("DELETE FROM reloc_src.{t} WHERE {where_clause}"),
                    params,
                ));
                // Workspace-wide rows (a session-less notification): copy, keep.
                tx.execute(
                    &format!(
                        "INSERT OR IGNORE INTO main.{t} ({list}) SELECT {list} FROM reloc_src.{t} WHERE {}",
                        ownerless_conds.join(" AND ")
                    ),
                    [],
                )?;
                continue;
            }
            // Assets are content-addressed and may be shared with the sibling:
            // copy the ones our sessions use, never remove them from the source.
            if name == "assets" && src_table_names.contains("asset_uses") {
                tx.execute(
                    &format!(
                        "INSERT OR IGNORE INTO main.{t} ({list}) SELECT {list} FROM reloc_src.{t} WHERE hash IN (SELECT asset_hash FROM reloc_src.asset_uses WHERE session_id IN (SELECT id FROM temp.reloc_ids))"
                    ),
                    [],
                )?;
                continue;
            }
            // Workspace-wide state (ui_state, db_agents, mcp_*): copy, keep.
            tx.execute_batch(&format!(
                "INSERT OR IGNORE INTO main.{t} ({list}) SELECT {list} FROM reloc_src.{t}"
            ))?;
        }
        rekey_cwd_columns(&tx, &owned_cwds, to_root)?;
        tx.commit()?;
    }
    // Second transaction, source file only. Runs after the copy committed —
    // the assets filter above read reloc_src.asset_uses.
    if !source_deletes.is_empty() {
        let tx2 = conn.transaction()?;
        tx2.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        for (sql, params) in source_deletes {
            tx2.execute(&sql, params_from_iter(params.iter().map(JsText::new)))?;
        }
        tx2.commit()?;
    }
    Ok(())
}

/// File metadata as Node's `Stats` exposes it to `fs.cp`.
#[derive(Clone, Copy, Debug)]
struct Stat {
    kind: Kind,
    ino: u64,
    dev: u64,
    mode: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Dir,
    File,
    Symlink,
    Device,
    Socket,
    Fifo,
    Unknown,
}

impl Stat {
    fn of(m: &std::fs::Metadata) -> Stat {
        let ft = m.file_type();
        #[cfg(unix)]
        let (ino, dev, mode, kind) = {
            use std::os::unix::fs::{FileTypeExt, MetadataExt};
            let kind = if ft.is_dir() {
                Kind::Dir
            } else if ft.is_file() {
                Kind::File
            } else if ft.is_symlink() {
                Kind::Symlink
            } else if ft.is_char_device() || ft.is_block_device() {
                Kind::Device
            } else if ft.is_socket() {
                Kind::Socket
            } else if ft.is_fifo() {
                Kind::Fifo
            } else {
                Kind::Unknown
            };
            (m.ino(), m.dev(), m.mode(), kind)
        };
        #[cfg(not(unix))]
        let (ino, dev, mode, kind) = {
            let kind = if ft.is_dir() {
                Kind::Dir
            } else if ft.is_file() {
                Kind::File
            } else if ft.is_symlink() {
                Kind::Symlink
            } else {
                Kind::Unknown
            };
            (
                0,
                0,
                if m.permissions().readonly() {
                    0o444
                } else {
                    0o666
                },
                kind,
            )
        };
        Stat {
            kind,
            ino,
            dev,
            mode,
        }
    }

    fn is_dir(&self) -> bool {
        self.kind == Kind::Dir
    }
}

/// `fs.promises.cp(src, dest, {recursive: true, force: false,
/// errorOnExist: false})` (node 22's `internal/fs/cp/cp.js`): no filter,
/// no dereference, symlinks re-pointed at absolute targets, an existing
/// destination file left as it is.
mod cp {
    use super::*;

    fn lstat(p: &str) -> Result<Stat, FsError> {
        std::fs::symlink_metadata(p)
            .map(|m| Stat::of(&m))
            .map_err(|e| FsError::new(&e, "lstat", Some(p), None))
    }

    /// `stat`, with `ENOENT` as `None`.
    fn stat_opt(p: &str) -> Result<Option<Stat>, FsError> {
        match std::fs::metadata(p) {
            Ok(m) => Ok(Some(Stat::of(&m))),
            Err(e) if is_enoent(&e) => Ok(None),
            Err(e) => Err(FsError::new(&e, "stat", Some(p), None)),
        }
    }

    /// A `SystemError` (`ERR_FS_CP_*`): `<prefix>: cp returned <code>
    /// (<message>) <path>`.
    fn system_error(key: &str, prefix: &str, code: &str, message: &str, path: &str) -> FsError {
        FsError {
            code: Some(key.to_owned()),
            message: format!("{prefix}: cp returned {code} ({message}) {path}"),
        }
    }

    fn einval(message: &str, path: &str) -> FsError {
        system_error(
            "ERR_FS_CP_EINVAL",
            "Invalid src or dest",
            "EINVAL",
            message,
            path,
        )
    }

    /// `areIdentical`.
    fn identical(src: &Stat, dest: &Stat) -> bool {
        dest.ino != 0 && dest.dev != 0 && dest.ino == src.ino && dest.dev == src.dev
    }

    /// `isSrcSubdir`: every segment of the resolved `src` starts the
    /// resolved `dest`.
    fn is_src_subdir(src: &str, dest: &str) -> bool {
        let parts = |p: &str| -> Vec<String> {
            node_path::resolve(&[p])
                .split('/')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let (s, d) = (parts(src), parts(dest));
        s.iter().enumerate().all(|(i, c)| d.get(i) == Some(c))
    }

    pub fn cp(src: &str, dest: &str) -> Result<(), FsError> {
        let (src_stat, dest_stat) = check_paths(src, dest)?;
        check_parent_paths(src, &src_stat, dest)?;
        check_parent_dir(dest_stat.as_ref(), src, dest)
    }

    fn check_paths(src: &str, dest: &str) -> Result<(Stat, Option<Stat>), FsError> {
        let src_stat = lstat(src)?;
        let dest_stat = match std::fs::symlink_metadata(dest) {
            Ok(m) => Some(Stat::of(&m)),
            Err(e) if is_enoent(&e) => None,
            Err(e) => return Err(FsError::new(&e, "lstat", Some(dest), None)),
        };
        if let Some(d) = &dest_stat {
            if identical(&src_stat, d) {
                return Err(einval("src and dest cannot be the same", dest));
            }
            if src_stat.is_dir() && !d.is_dir() {
                return Err(system_error(
                    "ERR_FS_CP_DIR_TO_NON_DIR",
                    "Cannot overwrite non-directory with directory",
                    "EISDIR",
                    &format!("cannot overwrite non-directory {dest} with directory {src}"),
                    dest,
                ));
            }
            if !src_stat.is_dir() && d.is_dir() {
                return Err(system_error(
                    "ERR_FS_CP_NON_DIR_TO_DIR",
                    "Cannot overwrite directory with non-directory",
                    "ENOTDIR",
                    &format!("cannot overwrite directory {dest} with non-directory {src}"),
                    dest,
                ));
            }
        }
        if src_stat.is_dir() && is_src_subdir(src, dest) {
            return Err(einval(
                &format!("cannot copy {src} to a subdirectory of self {dest}"),
                dest,
            ));
        }
        Ok((src_stat, dest_stat))
    }

    /// `checkParentPaths`: no parent of `dest` (followed) is `src` itself.
    fn check_parent_paths(src: &str, src_stat: &Stat, dest: &str) -> Result<(), FsError> {
        let src_parent = node_path::resolve(&[&node_path::dirname(src)]);
        let dest_parent = node_path::resolve(&[&node_path::dirname(dest)]);
        if dest_parent == src_parent || dest_parent == "/" {
            return Ok(());
        }
        match stat_opt(&dest_parent)? {
            None => Ok(()),
            Some(st) if identical(src_stat, &st) => Err(einval(
                &format!("cannot copy {src} to a subdirectory of self {dest}"),
                dest,
            )),
            Some(_) => check_parent_paths(src, src_stat, &dest_parent),
        }
    }

    fn check_parent_dir(dest_stat: Option<&Stat>, src: &str, dest: &str) -> Result<(), FsError> {
        let dest_parent = node_path::dirname(dest);
        if stat_opt(&dest_parent)?.is_none() {
            node_fs::mkdir_recursive(&dest_parent, 0o777)?;
        }
        get_stats_for_copy(dest_stat, src, dest)
    }

    fn get_stats_for_copy(dest_stat: Option<&Stat>, src: &str, dest: &str) -> Result<(), FsError> {
        let src_stat = lstat(src)?;
        match src_stat.kind {
            Kind::Dir => on_dir(&src_stat, dest_stat, src, dest),
            Kind::File | Kind::Device => on_file(&src_stat, dest_stat, src, dest),
            Kind::Symlink => on_link(dest_stat, src, dest),
            Kind::Socket => Err(system_error(
                "ERR_FS_CP_SOCKET",
                "Cannot copy a socket file",
                "EINVAL",
                &format!("cannot copy a socket file: {dest}"),
                dest,
            )),
            Kind::Fifo => Err(system_error(
                "ERR_FS_CP_FIFO_PIPE",
                "Cannot copy a FIFO pipe",
                "EINVAL",
                &format!("cannot copy a FIFO pipe: {dest}"),
                dest,
            )),
            Kind::Unknown => Err(system_error(
                "ERR_FS_CP_UNKNOWN",
                "Cannot copy an unknown file type",
                "EINVAL",
                &format!("cannot copy an unknown file type: {dest}"),
                dest,
            )),
        }
    }

    fn chmod(dest: &str, mode: u32) -> Result<(), FsError> {
        node_fs::chmod(dest, mode & 0o7777).map_err(|e| FsError::new(&e, "chmod", Some(dest), None))
    }

    /// `onFile`: a new file is copied (then given the source's mode); an
    /// existing one is skipped.
    fn on_file(
        src_stat: &Stat,
        dest_stat: Option<&Stat>,
        src: &str,
        dest: &str,
    ) -> Result<(), FsError> {
        if dest_stat.is_some() {
            return Ok(());
        }
        std::fs::copy(src, dest)
            .map_err(|e| FsError::new(&e, "copyfile", Some(src), Some(dest)))?;
        chmod(dest, src_stat.mode)
    }

    fn on_dir(
        src_stat: &Stat,
        dest_stat: Option<&Stat>,
        src: &str,
        dest: &str,
    ) -> Result<(), FsError> {
        if dest_stat.is_some() {
            return copy_dir(src, dest);
        }
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o777);
        b.create(dest)
            .map_err(|e| FsError::new(&e, "mkdir", Some(dest), None))?;
        copy_dir(src, dest)?;
        chmod(dest, src_stat.mode)
    }

    /// `copyDir`: the entries in the order `opendir` reads them.
    fn copy_dir(src: &str, dest: &str) -> Result<(), FsError> {
        let dir =
            std::fs::read_dir(src).map_err(|e| FsError::new(&e, "opendir", Some(src), None))?;
        for entry in dir {
            let entry = entry.map_err(|e| FsError::new(&e, "readdir", None, None))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let src_item = node_path::join(&[src, &name]);
            let dest_item = node_path::join(&[dest, &name]);
            let (_, dest_stat) = check_paths(&src_item, &dest_item)?;
            get_stats_for_copy(dest_stat.as_ref(), &src_item, &dest_item)?;
        }
        Ok(())
    }

    fn readlink(p: &str) -> io::Result<String> {
        std::fs::read_link(p).map(|t| t.to_string_lossy().into_owned())
    }

    fn symlink(target: &str, path: &str) -> Result<(), FsError> {
        node_fs::symlink(target, path)
            .map_err(|e| FsError::new(&e, "symlink", Some(target), Some(path)))
    }

    fn on_link(dest_stat: Option<&Stat>, src: &str, dest: &str) -> Result<(), FsError> {
        let mut resolved_src =
            readlink(src).map_err(|e| FsError::new(&e, "readlink", Some(src), None))?;
        if !node_path::is_absolute(&resolved_src) {
            resolved_src = node_path::resolve(&[&node_path::dirname(src), &resolved_src]);
        }
        if dest_stat.is_none() {
            return symlink(&resolved_src, dest);
        }
        let mut resolved_dest = match readlink(dest) {
            Ok(t) => t,
            // A regular file there: the symlink call fails on it.
            Err(e) if matches!(node_fs::code(&e).as_deref(), Some("EINVAL" | "UNKNOWN")) => {
                return symlink(&resolved_src, dest);
            }
            Err(e) => return Err(FsError::new(&e, "readlink", Some(dest), None)),
        };
        if !node_path::is_absolute(&resolved_dest) {
            resolved_dest = node_path::resolve(&[&node_path::dirname(dest), &resolved_dest]);
        }
        if is_src_subdir(&resolved_src, &resolved_dest) {
            return Err(einval(
                &format!("cannot copy {resolved_src} to a subdirectory of self {resolved_dest}"),
                dest,
            ));
        }
        let src_stat = std::fs::metadata(src)
            .map(|m| Stat::of(&m))
            .map_err(|e| FsError::new(&e, "stat", Some(src), None))?;
        if src_stat.is_dir() && is_src_subdir(&resolved_dest, &resolved_src) {
            return Err(system_error(
                "ERR_FS_CP_SYMLINK_TO_SUBDIRECTORY",
                "Cannot overwrite symlink in subdirectory of self",
                "EINVAL",
                &format!("cannot overwrite {resolved_dest} with {resolved_src}"),
                dest,
            ));
        }
        std::fs::remove_file(dest).map_err(|e| FsError::new(&e, "unlink", Some(dest), None))?;
        symlink(&resolved_src, dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_names() {
        let id = "0123abcd-ABCD-4ef0-89ab-0123456789AB";
        assert_eq!(session_id_of(&format!("{id}.jsonl")), Some(id));
        assert_eq!(session_id_of(&format!("{id}.JsOnL")), Some(id));
        for bad in [
            format!("{id}.jsonl.bak"),
            format!("{id}jsonl"),
            format!("x{id}.jsonl"),
            id.to_owned(),
            format!("{}g.jsonl", &id[..35]),
            format!("{}_{}.jsonl", &id[..8], &id[9..]),
            "0123abcd-abcd-4ef0-89ab-0123456789ab.jsonl\n".into(),
            "0123abcd-abcd-4ef0-89ab-0123456789\u{e9}.jsonl".into(),
        ] {
            assert_eq!(session_id_of(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn set_semantics() {
        let mut ids = vec![];
        for k in [
            SessionKey::Str("a".into()),
            SessionKey::Str("a".into()),
            SessionKey::Num(5.0),
            SessionKey::Num(5.0),
            SessionKey::Num(0.0),
            SessionKey::Num(-0.0),
            SessionKey::Str("5".into()),
            SessionKey::Null,
            SessionKey::Null,
            SessionKey::Blob(vec![1]),
            SessionKey::Blob(vec![1]),
        ] {
            add(&mut ids, k);
        }
        assert_eq!(ids.len(), 7);
        assert_eq!(
            Value::Array(ids.iter().map(SessionKey::to_json).collect()).to_string(),
            r#"["a",5,0,"5",null,{"type":"Buffer","data":[1]},{"type":"Buffer","data":[1]}]"#
        );
    }

    #[test]
    fn result_shape() {
        let mut r = RelocateResult::default();
        assert_eq!(
            Value::Object(r.to_json()).to_string(),
            r#"{"moved":0,"skipped":0,"failed":[]}"#
        );
        r.moved = 2;
        r.skipped = 1;
        r.failed.push(("x".into(), "boom".into()));
        r.data_error = Some("assets: no".into());
        assert_eq!(
            Value::Object(r.to_json()).to_string(),
            r#"{"moved":2,"skipped":1,"failed":[{"sessionId":"x","error":"boom"}],"dataError":"assets: no"}"#
        );
    }
}
