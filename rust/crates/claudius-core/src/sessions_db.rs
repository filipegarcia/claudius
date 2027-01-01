//! Per-project `sessions` / `session_usage` rows — port of
//! `lib/server/sessions-db.ts` (with its legacy `session-titles.json`
//! fallback) and `lib/server/session-usage-db.ts`.
//!
//! Same SQL, same column semantics, so a row written by the TS backend reads
//! back identically here and vice versa.

use std::path::PathBuf;

use claudius_agent::js;
use rusqlite::OptionalExtension;
use rusqlite::types::ValueRef;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::asset_list::Cell;
use crate::db::{Mode, open_db};
use crate::sql_text::{self, JsText};
use crate::{js_num, js_params, js_string, now_ms, paths};

/// `GoalEndedBy` (CC 2.1.354): how a goal ended. `Achieved`: the objective
/// was met; `Limit`: only a stop condition the user wrote into the goal
/// ("… or stop after 20 turns") ended it, without success.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GoalEndedBy {
    Achieved,
    Limit,
}

impl GoalEndedBy {
    /// The `goal_ended_by` column's text (and the JSON string).
    pub fn as_str(self) -> &'static str {
        match self {
            GoalEndedBy::Achieved => "achieved",
            GoalEndedBy::Limit => "limit",
        }
    }
}

/// Resolved per-session goal state. `goal == None` means no goal is set;
/// `achieved` means the goal has ENDED (sticky until it is cleared or
/// replaced), and `ended_by` says how: a goal ended by its user-written
/// limit is `achieved: true, ended_by: Some(Limit)`. `achieved_at` is the
/// end time either way. Serializes in the TS key order.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGoal {
    pub goal: Option<String>,
    pub achieved: bool,
    pub summary: Option<String>,
    pub set_at: Option<i64>,
    pub achieved_at: Option<i64>,
    pub ended_by: Option<GoalEndedBy>,
}

/// A `sessions` row as `listIndexedSessions` hands it to JS: each column as
/// stored ([`Cell`]; a foreign writer's BLOB id is a `Buffer`, a NULL `null`).
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub id: Cell,
    pub cwd: Cell,
    pub title: Cell,
    pub model: Cell,
    pub created_at: Cell,
    pub updated_at: Cell,
    pub last_seen_at: Cell,
}

/// `upsertSession`'s statement.
///
/// CC 2.1.337 parity ("Fixed sessions jumping to the top of the session list
/// when you click them"): an existing row keeps its `last_seen_at`.
const UPSERT_SESSION: &str =
    "INSERT INTO sessions(id, cwd, title, model, created_at, updated_at, last_seen_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               cwd          = excluded.cwd,
               model        = COALESCE(excluded.model, sessions.model)";

/// `upsertSession` — title is only written on INSERT; model is COALESCEd.
pub fn upsert_session(
    id: &str,
    cwd: &str,
    model: Option<&str>,
    title: Option<&str>,
) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let now = now_ms();
    db.with(|c| {
        c.execute(
            UPSERT_SESSION,
            js_params![id, cwd, title, model, now, now, now],
        )
    })?;
    Ok(())
}

/// [`upsert_session`] of the model `setModel` got as it came (U21c1a), bound
/// as better-sqlite3 binds `opts.model ?? null` ([`sql_text::bind_js_args`]):
/// a number is a REAL, so `5` reads back `"5.0"` from the TEXT column; an
/// array spreads into the statement's parameters (`["x"]` stores `"x"`, and
/// any other length miscounts them); an object binds nothing, and a
/// boolean is a `TypeError`. A bind that fails is the `Err`, before
/// anything is written (`setModel` swallows it, so the row keeps its model).
pub fn upsert_session_value(
    id: &str,
    cwd: &str,
    model: Option<&Value>,
    title: Option<&str>,
) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    // `Date.now()`, a JS number: a REAL the INTEGER columns store as is.
    let now = json!(now_ms());
    let args = [
        json!(id),
        json!(cwd),
        title.map_or(Value::Null, |t| json!(t)),
        model.cloned().unwrap_or(Value::Null),
        now.clone(),
        now.clone(),
        now,
    ];
    db.with(|c| {
        let mut st = c.prepare(UPSERT_SESSION)?;
        st.execute(sql_text::js_args(&st, &args)?)
    })?;
    Ok(())
}

pub fn touch_session(cwd: &str, id: &str) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let now = now_ms();
    db.with(|c| {
        c.execute(
            "UPDATE sessions SET updated_at = ?, last_seen_at = ? WHERE id = ?",
            js_params![now, now, id],
        )
    })?;
    Ok(())
}

/// `getSessionTitle`: the row's title when it isn't empty, as stored (TEXT
/// decoded as lossy UTF-8, like better-sqlite3). Otherwise the legacy
/// `session-titles.json` entry ([`read_legacy_title`]), copied into the row
/// (best effort: only `title` on an existing row, a new row stamped now) and
/// returned untrimmed. Fails when the database can't be opened or read, and
/// on a BLOB title (TS hands back a `Buffer`; see [`get_session_title_cell`]).
pub fn get_session_title(cwd: &str, id: &str) -> anyhow::Result<Option<String>> {
    match get_session_title_cell(cwd, id)? {
        None => Ok(None),
        Some(Cell::Text(t)) => Ok(Some(t)),
        Some(_) => anyhow::bail!("the title is not a string"),
    }
}

/// [`get_session_title`] as JS gets it: a truthy title as stored (a BLOB is
/// a `Buffer`), else the legacy entry as a string.
pub fn get_session_title_cell(cwd: &str, id: &str) -> anyhow::Result<Option<Cell>> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let t: Option<Cell> = db.with(|c| {
        c.query_row(
            "SELECT title FROM sessions WHERE id = ?",
            js_params![id],
            |r| Ok(Cell::read(r.get_ref(0)?)),
        )
        .optional()
    })?;
    if let Some(t) = t.filter(Cell::truthy) {
        return Ok(Some(t));
    }
    let Some(legacy) = read_legacy_title(id) else {
        return Ok(None);
    };
    let now = now_ms();
    let _ = db.with(|c| {
        c.execute(
            "INSERT INTO sessions(id, cwd, title, created_at, updated_at, last_seen_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title",
            js_params![id, cwd, legacy, now, now, now],
        )
    });
    Ok(Some(Cell::Text(legacy)))
}

/// `~/.claude/.claudius/session-titles.json`: the cross-cwd title store that
/// predates the per-project database (`lib/server/session-titles.ts`). Read
/// as a fallback title, and written only to drop a deleted session's entry
/// ([`delete_legacy_title`], CC 2.1.314).
pub fn legacy_titles_path() -> PathBuf {
    paths::claudius_root().join("session-titles.json")
}

/// `readLegacyTitle(id)`: `JSON.parse(file).titles?.[id]` when that is a
/// string JS `trim()` leaves non-empty, returned untrimmed. The file is read
/// as lossy UTF-8 (a BOM stays, and fails the parse); `version` isn't
/// checked. Any read or parse failure is `None`.
pub fn read_legacy_title(id: &str) -> Option<String> {
    let bytes = std::fs::read(legacy_titles_path()).ok()?;
    let parsed = js::json_parse(&String::from_utf8_lossy(&bytes)).ok()?;
    let title = legacy_member(parsed.as_object()?.get("titles")?, id)?;
    (!js::trim(&title).is_empty()).then_some(title)
}

/// `titles[id]` when it is a string: an object's own property, an array's
/// element, or a string's UTF-16 code unit at that index (a lone surrogate
/// becomes U+FFFD, as it would once written out as UTF-8). Inherited
/// properties (`length`, `constructor`, ...) are never strings.
fn legacy_member(titles: &Value, id: &str) -> Option<String> {
    match titles {
        Value::Object(m) => m.get(id)?.as_str().map(str::to_owned),
        Value::Array(a) => a
            .get(js::array_index(id)? as usize)?
            .as_str()
            .map(str::to_owned),
        Value::String(s) => {
            let unit = s.encode_utf16().nth(js::array_index(id)? as usize)?;
            Some(
                char::decode_utf16([unit])
                    .map(|c| c.unwrap_or('\u{fffd}'))
                    .collect(),
            )
        }
        _ => None,
    }
}

/// `getSessionTitlesByCwd(pairs)`: the stored titles for `(cwd, id)` pairs,
/// keyed `{cwd}:{id}`, or `*:{id}` for a pair without a (non-empty) cwd.
/// Pairs with an empty id are skipped.
///
/// Each cwd's DB is probed read-only (one that won't open is passed over);
/// cwd-less ids are looked up in every workspace's DB in store order, the
/// first title winning, until none is missing; any pair still missing then
/// gets the legacy `session-titles.json` entry. Titles are returned
/// untrimmed but only when JS `trim()` leaves something. As in TS, it
/// throws where `.trim()` would land on a non-string (a truthy number or
/// BLOB title, a legacy entry that isn't a string, an inherited property
/// such as `constructor`), on a `null` workspace entry, and on a query
/// error (a DB without the `sessions` table).
pub fn get_session_titles_by_cwd(
    pairs: &[(Option<&str>, &str)],
) -> anyhow::Result<indexmap::IndexMap<String, String>> {
    let ids: Vec<Cell> = pairs
        .iter()
        .map(|&(_, id)| Cell::Text(id.to_owned()))
        .collect();
    let pairs: Vec<(Option<&str>, &Cell)> = pairs
        .iter()
        .zip(&ids)
        .map(|(&(cwd, _), id)| (cwd, id))
        .collect();
    get_session_titles_by_cwd_cells(&pairs)
}

/// [`get_session_titles_by_cwd`] for ids as JS holds them (`/api/sessions/all`
/// passes the ids of DB-only rows, which can be `null` or a `Buffer`): a
/// falsy id is skipped, the others are bound as they are (a `Buffer` as a
/// BLOB) and keyed by their `String()`.
pub fn get_session_titles_by_cwd_cells(
    pairs: &[(Option<&str>, &Cell)],
) -> anyhow::Result<indexmap::IndexMap<String, String>> {
    let mut by_cwd: indexmap::IndexMap<&str, Vec<&Cell>> = indexmap::IndexMap::new();
    let mut no_cwd: Vec<&Cell> = Vec::new();
    for &(cwd, id) in pairs {
        if !id.truthy() {
            continue;
        }
        match cwd.filter(|c| !c.is_empty()) {
            Some(cwd) => by_cwd.entry(cwd).or_default().push(id),
            None => no_cwd.push(id),
        }
    }
    let mut out = indexmap::IndexMap::new();
    for (cwd, ids) in &by_cwd {
        probe_titles(cwd, ids, &mut out, false)?;
    }
    if !no_cwd.is_empty() {
        let workspaces = crate::workspaces::list_raw().unwrap_or_default();
        for ws in &workspaces {
            let root = match ws {
                Value::Null => anyhow::bail!("Cannot read properties of null (reading 'rootPath')"),
                Value::Object(m) => m.get("rootPath").filter(|v| js::truthy(v)),
                _ => None,
            };
            let Some(root) = root else { continue };
            let still_missing: Vec<&Cell> = no_cwd
                .iter()
                .filter(|id| !out.contains_key(&format!("*:{}", id.to_js_string())))
                .copied()
                .collect();
            if still_missing.is_empty() {
                break;
            }
            // `openDb` rejects a non-string root, which `probeCwd` catches.
            if let Some(root) = root.as_str() {
                probe_titles(root, &still_missing, &mut out, true)?;
            }
        }
    }
    let Some(legacy) = read_legacy_titles_map() else {
        return Ok(out);
    };
    for &(cwd, id) in pairs {
        if !id.truthy() {
            continue;
        }
        let id = id.to_js_string();
        let key = match cwd.filter(|c| !c.is_empty()) {
            Some(cwd) => format!("{cwd}:{id}"),
            None => format!("*:{id}"),
        };
        if out.contains_key(&key) {
            continue;
        }
        match legacy_property(&legacy, &id) {
            LegacyProperty::Own(Value::String(t)) => {
                if !js::trim(t).is_empty() {
                    out.insert(key, t.clone());
                }
            }
            LegacyProperty::Own(v) if !js::truthy(v) => {}
            LegacyProperty::Own(_) | LegacyProperty::Inherited => {
                anyhow::bail!("t.trim is not a function")
            }
            LegacyProperty::Undefined => {}
        }
    }
    Ok(out)
}

/// `probeCwd(cwd, ids, out, {unkeyed})`: `SELECT id, title FROM sessions
/// WHERE title IS NOT NULL AND id IN (...)` in chunks of 500 ids, on the
/// read-only handle (no handle: nothing). The first title per key wins.
fn probe_titles(
    cwd: &str,
    ids: &[&Cell],
    out: &mut indexmap::IndexMap<String, String>,
    unkeyed: bool,
) -> anyhow::Result<()> {
    let Ok(db) = open_db(cwd, Mode::ReadOnly) else {
        return Ok(());
    };
    for chunk in ids.chunks(500) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT id, title FROM sessions WHERE title IS NOT NULL AND id IN ({placeholders})"
        );
        let rows = db.with(|c| {
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map(
                rusqlite::params_from_iter(chunk.iter().map(JsText::new)),
                |r| Ok((js_string(r.get_ref(0)?), probe_title(r.get_ref(1)?))),
            )?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })?;
        for (id, title) in rows {
            let Some(title) = title? else { continue };
            let key = if unkeyed {
                format!("*:{id}")
            } else {
                format!("{cwd}:{id}")
            };
            out.entry(key).or_insert(title);
        }
    }
    Ok(())
}

/// `String(v)` for a column value as better-sqlite3 returns it.
pub(crate) fn js_string(v: ValueRef) -> String {
    match v {
        ValueRef::Null => "null".into(),
        ValueRef::Integer(n) => js::number_to_string(n as f64),
        ValueRef::Real(f) if f.is_infinite() => {
            if f > 0.0 { "Infinity" } else { "-Infinity" }.into()
        }
        ValueRef::Real(f) => js::number_to_string(f),
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into_owned(),
    }
}

/// `if (!r.title || !r.title.trim()) continue;` for one row: `Ok(None)` to
/// skip it, an `Err` where `.trim` isn't a function.
fn probe_title(v: ValueRef) -> anyhow::Result<Option<String>> {
    match v {
        ValueRef::Null | ValueRef::Integer(0) => Ok(None),
        // `-0.0` too.
        ValueRef::Real(0.0) => Ok(None),
        ValueRef::Text(t) => {
            let t = String::from_utf8_lossy(t).into_owned();
            Ok((!js::trim(&t).is_empty()).then_some(t))
        }
        _ => anyhow::bail!("r.title.trim is not a function"),
    }
}

/// `readLegacyTitlesMap()`: `JSON.parse(file).titles` when it is an object
/// or array with at least one own key (`Object.keys(...).length > 0`).
fn read_legacy_titles_map() -> Option<Value> {
    let bytes = std::fs::read(legacy_titles_path()).ok()?;
    let parsed = js::json_parse(&String::from_utf8_lossy(&bytes)).ok()?;
    let titles = parsed.as_object()?.get("titles")?;
    let has_keys = match titles {
        Value::Object(m) => !m.is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => false,
    };
    has_keys.then(|| titles.clone())
}

enum LegacyProperty<'a> {
    Own(&'a Value),
    /// A property of `Object.prototype` (or `Array.prototype`): a function,
    /// the prototype itself, or an array's non-zero `length`; all truthy.
    Inherited,
    Undefined,
}

/// JS `legacy[id]` on the parsed titles object or array.
fn legacy_property<'a>(legacy: &'a Value, id: &str) -> LegacyProperty<'a> {
    use crate::mcp_config::{ARRAY_PROTOTYPE_KEYS, OBJECT_PROTOTYPE_KEYS};
    let own = match legacy {
        Value::Object(m) => m.get(id),
        Value::Array(a) => js::array_index(id).and_then(|n| a.get(n as usize)),
        _ => None,
    };
    if let Some(v) = own {
        return LegacyProperty::Own(v);
    }
    let inherited = OBJECT_PROTOTYPE_KEYS.contains(&id)
        || (legacy.is_array() && ARRAY_PROTOTYPE_KEYS.contains(&id));
    if inherited {
        LegacyProperty::Inherited
    } else {
        LegacyProperty::Undefined
    }
}

/// `retitleIndexedSession(id, title)` (CC 2.1.309): re-title an already
/// indexed session from a path with no live `Session` (the non-live branch
/// of `/api/sessions/rename`). Every title reader prefers this row over the
/// transcript's `customTitle`, so a rename that only reached the JSONL left
/// the old title shadowing it.
///
/// It walks the workspaces Claudius knows about ([`workspaces::list_raw`],
/// so the bootstrap runs), skipping a falsy or already-seen root, probes
/// each one read-only (a workspace without a database is never given one)
/// and updates the row where it exists. One workspace's read-write open or
/// update failing is swallowed, so earlier updates still count. Returns how
/// many rows were updated.
///
/// `Err` is what the TS lets throw: `ws.rootPath` on a `null` store entry,
/// and a read-only probe whose `sessions` table is missing (its `prepare`
/// is outside the `try`). The route reads a throw as 0 updates.
pub fn retitle_indexed_session(id: &str, title: &str) -> Result<u64, String> {
    let trimmed = js::trim(title);
    if id.is_empty() || trimmed.is_empty() {
        return Ok(0);
    }
    let workspaces = crate::workspaces::list_raw().unwrap_or_default();
    let mut updated = 0u64;
    let mut seen: Vec<&str> = Vec::new();
    for ws in &workspaces {
        let root = match ws {
            Value::Null => {
                return Err("Cannot read properties of null (reading 'rootPath')".into());
            }
            Value::Object(m) => m.get("rootPath"),
            _ => None,
        };
        // `if (!root || seen.has(root)) continue`. Only a string root gets
        // past `openDb`, which a non-string one makes throw (caught there),
        // so its place in `seen` can't change what happens.
        let Some(root) = root.filter(|v| js::truthy(v)).and_then(Value::as_str) else {
            continue;
        };
        if seen.contains(&root) {
            continue;
        }
        seen.push(root);
        let Ok(ro) = open_db(root, Mode::ReadOnly) else {
            continue;
        };
        let hit = ro
            .with(|c| {
                c.query_row(
                    "SELECT 1 FROM sessions WHERE id = ?",
                    [JsText::new(id)],
                    |_| Ok(()),
                )
                .optional()
            })
            .map_err(|e| crate::db::sqlite_message(&e))?;
        if hit.is_none() {
            continue;
        }
        let now = now_ms();
        let changed = open_db(root, Mode::ReadWrite).ok().and_then(|db| {
            db.with(|c| {
                c.execute(
                    "UPDATE sessions SET title = ?, updated_at = ? WHERE id = ?",
                    js_params![trimmed, now, id],
                )
            })
            .ok()
        });
        // `catch {}`: one workspace's failure must not hide earlier updates.
        updated += changed.unwrap_or(0) as u64;
    }
    Ok(updated)
}

/// `deleteIndexedSession(id)` (CC 2.1.314): a deleted session must not come
/// back in history as an almost empty entry. `/api/sessions/all` lists every
/// titled row the SDK no longer returns, so the delete drops the row.
///
/// Same walk as [`retitle_indexed_session`]: the workspaces Claudius knows
/// ([`workspaces::list_raw`](crate::workspaces::list_raw)), a falsy or seen
/// root skipped, a read-only probe first (no database is created), then the
/// row deleted where it exists; one workspace's read-write open or delete
/// failing is swallowed. Returns how many rows went. `Err` is what the TS
/// lets throw (a `null` store entry, a probe without a `sessions` table),
/// which the delete route ignores.
pub fn delete_indexed_session(id: &str) -> Result<u64, String> {
    if id.is_empty() {
        return Ok(0);
    }
    let workspaces = crate::workspaces::list_raw().unwrap_or_default();
    let mut deleted = 0u64;
    let mut seen: Vec<&str> = Vec::new();
    for ws in &workspaces {
        let root = match ws {
            Value::Null => {
                return Err("Cannot read properties of null (reading 'rootPath')".into());
            }
            Value::Object(m) => m.get("rootPath"),
            _ => None,
        };
        let Some(root) = root.filter(|v| js::truthy(v)).and_then(Value::as_str) else {
            continue;
        };
        if seen.contains(&root) {
            continue;
        }
        seen.push(root);
        let Ok(ro) = open_db(root, Mode::ReadOnly) else {
            continue;
        };
        let hit = ro
            .with(|c| {
                c.query_row(
                    "SELECT 1 FROM sessions WHERE id = ?",
                    [JsText::new(id)],
                    |_| Ok(()),
                )
                .optional()
            })
            .map_err(|e| crate::db::sqlite_message(&e))?;
        if hit.is_none() {
            continue;
        }
        let changed = open_db(root, Mode::ReadWrite).ok().and_then(|db| {
            db.with(|c| c.execute("DELETE FROM sessions WHERE id = ?", js_params![id]))
                .ok()
        });
        // `catch {}`: one workspace's failure must not undo earlier deletes.
        deleted += changed.unwrap_or(0) as u64;
    }
    Ok(deleted)
}

/// `deleteSessionTitle(id)` (`lib/server/session-titles.ts`), which the
/// delete route calls before [`delete_indexed_session`]: the legacy entry
/// would otherwise be copied back into a row by [`get_session_title`].
///
/// The store is `JSON.parse` of the file when that is an object with
/// `version === 1` and a truthy object (or array) `titles`, else an empty
/// one. Only when `titles` has `id` as an own key is the entry deleted and
/// the whole store written back as `JSON.stringify(store, null, 2)` (other
/// keys kept): `mkdir -p`, a `<file>.<pid>.<ms>.tmp`, renamed over the file.
/// `Err` is the failing step's Node message (the route ignores it).
///
/// The TS module reads the file once per process and keeps it; this reads
/// it on every call.
pub fn delete_legacy_title(id: &str) -> Result<(), String> {
    // From the read to the rename: two deletes at once would each put the
    // other's title back (GF211).
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let file = legacy_titles_path();
    let path = file.to_string_lossy();
    let store = std::fs::read(&file)
        .ok()
        .and_then(|bytes| crate::js_string::parse(&String::from_utf8_lossy(&bytes)).ok())
        .filter(|v| {
            v.get("version").and_then(Value::as_f64) == Some(1.0)
                && v.get("titles")
                    .is_some_and(|t| js::truthy(t) && (t.is_object() || t.is_array()))
        });
    let Some(mut store) = store else {
        return Ok(());
    };
    let Some(Value::Object(titles)) = store.get_mut("titles") else {
        return Ok(());
    };
    if titles.shift_remove(id).is_none() {
        return Ok(());
    }
    let dir = file.parent().map(|d| d.to_string_lossy().into_owned());
    if let Some(dir) = dir {
        crate::node_fs::mkdir_recursive(&dir, 0o777).map_err(|e| e.message)?;
    }
    let tmp = format!("{path}.{}.{}.tmp", std::process::id(), now_ms());
    crate::node_fs::write_file(&tmp, &crate::js_string::stringify_pretty(&store), 0o666)
        .map_err(|e| e.message)?;
    crate::node_fs::rename(&tmp, &path).map_err(|e| e.message)
}

/// `setSessionTitle`: the JS-trimmed title; an empty one clears it to NULL.
pub fn set_session_title(cwd: &str, id: &str, title: &str) -> anyhow::Result<()> {
    let trimmed = js::trim(title);
    let db = open_db(cwd, Mode::ReadWrite)?;
    let now = now_ms();
    db.with(|c| {
        if trimmed.is_empty() {
            c.execute(
                "UPDATE sessions SET title = NULL, updated_at = ? WHERE id = ?",
                js_params![now, id],
            )
        } else {
            c.execute(
                "INSERT INTO sessions(id, cwd, title, created_at, updated_at, last_seen_at)
                 VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET
                   title      = excluded.title,
                   updated_at = excluded.updated_at",
                js_params![id, cwd, trimmed, now, now, now],
            )
        }
    })?;
    Ok(())
}

/// `GOAL_COLUMNS`.
const GOAL_COLUMNS: &str =
    "goal, goal_achieved, goal_summary, goal_set_at, goal_achieved_at, goal_ended_by";

/// `endedByFor`: only an ended goal has a reason; a legacy ended row
/// (written before migration 027, NULL column) reads as `achieved`, the
/// only way a goal could end back then.
fn ended_by_for(achieved: bool, raw: Option<&str>) -> Option<GoalEndedBy> {
    if !achieved {
        return None;
    }
    Some(if raw == Some("limit") {
        GoalEndedBy::Limit
    } else {
        GoalEndedBy::Achieved
    })
}

fn goal_from_row(c: &rusqlite::Connection, id: &str) -> rusqlite::Result<SessionGoal> {
    let row = c
        .query_row(
            &format!("SELECT {GOAL_COLUMNS} FROM sessions WHERE id = ?"),
            js_params![id],
            |r| {
                Ok((
                    sql_text::get::<Option<String>, _>(r, 0)?,
                    r.get::<_, Option<i64>>(1)?,
                    sql_text::get::<Option<String>, _>(r, 2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    sql_text::get::<Option<String>, _>(r, 5)?,
                ))
            },
        )
        .optional()?;
    Ok(match row {
        Some((Some(goal), achieved, summary, set_at, achieved_at, ended_by))
            if !goal.is_empty() =>
        {
            let achieved = achieved == Some(1);
            SessionGoal {
                goal: Some(goal),
                achieved,
                summary,
                set_at,
                achieved_at,
                ended_by: ended_by_for(achieved, ended_by.as_deref()),
            }
        }
        _ => SessionGoal::default(),
    })
}

pub fn get_session_goal(cwd: &str, id: &str) -> SessionGoal {
    let Ok(db) = open_db(cwd, Mode::ReadWrite) else {
        return SessionGoal::default();
    };
    db.with(|c| goal_from_row(c, id)).unwrap_or_default()
}

pub fn set_session_goal(cwd: &str, id: &str, goal: &str) -> anyhow::Result<SessionGoal> {
    let trimmed = goal.trim();
    if trimmed.is_empty() {
        return clear_session_goal(cwd, id);
    }
    let db = open_db(cwd, Mode::ReadWrite)?;
    let now = now_ms();
    db.with(|c| {
        c.execute(
            "INSERT INTO sessions(id, cwd, goal, goal_achieved, goal_summary, goal_set_at, goal_achieved_at, created_at, updated_at, last_seen_at)
             VALUES (?, ?, ?, 0, NULL, ?, NULL, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               goal             = excluded.goal,
               goal_achieved    = 0,
               goal_summary     = NULL,
               goal_set_at      = excluded.goal_set_at,
               goal_achieved_at = NULL,
               goal_ended_by    = NULL,
               updated_at       = excluded.updated_at",
            js_params![id, cwd, trimmed, now, now, now, now],
        )
    })?;
    Ok(SessionGoal {
        goal: Some(trimmed.to_owned()),
        achieved: false,
        summary: None,
        set_at: Some(now),
        achieved_at: None,
        ended_by: None,
    })
}

pub fn clear_session_goal(cwd: &str, id: &str) -> anyhow::Result<SessionGoal> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    db.with(|c| {
        c.execute(
            "UPDATE sessions
                SET goal = NULL, goal_achieved = 0, goal_summary = NULL,
                    goal_set_at = NULL, goal_achieved_at = NULL, goal_ended_by = NULL,
                    updated_at = ?
              WHERE id = ?",
            js_params![now_ms(), id],
        )
    })?;
    Ok(SessionGoal::default())
}

/// `setGoalAchieved`: mark the current goal ended with a short summary:
/// achieved, or (CC 2.1.354) ended by the user-written limit only
/// (`GoalEndedBy::Limit`). A no-op when there's no goal to end; returns the
/// row as read back.
pub fn set_goal_achieved(
    cwd: &str,
    id: &str,
    summary: &str,
    ended_by: GoalEndedBy,
) -> anyhow::Result<SessionGoal> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let now = now_ms();
    let clean = Some(js::trim(summary)).filter(|s| !s.is_empty());
    Ok(db.with(|c| {
        c.execute(
            "UPDATE sessions
                SET goal_achieved = 1, goal_summary = ?, goal_achieved_at = ?, goal_ended_by = ?, updated_at = ?
              WHERE id = ? AND goal IS NOT NULL",
            js_params![clean, now, ended_by.as_str(), now, id],
        )?;
        goal_from_row(c, id)
    })?)
}

/// `getSessionState`: the session's JSON state bag as `JSON.parse` reads
/// it; empty without a row, a state, or when it isn't an object.
pub fn get_session_state(cwd: &str, id: &str) -> Map<String, Value> {
    read_session_state(cwd, id, Mode::ReadWrite).unwrap_or_default()
}

/// [`get_session_state`], with an `Err` for a database that is there but
/// can't be read.
pub fn try_session_state(cwd: &str, id: &str) -> anyhow::Result<Map<String, Value>> {
    let read = |mode| read_session_state(cwd, id, mode);
    let found = read(Mode::ReadWrite).or_else(|_| read(Mode::ReadOnly));
    found.or_else(|e| {
        if crate::open_tabs::holds_nothing(&e) || crate::open_tabs::no_database(cwd) {
            return Ok(Map::new());
        }
        Err(e)
    })
}

fn read_session_state(cwd: &str, id: &str, mode: Mode) -> anyhow::Result<Map<String, Value>> {
    let db = open_db(cwd, mode)?;
    let raw: Option<Option<String>> = db
        .with(|c| {
            c.query_row(
                "SELECT state FROM sessions WHERE id = ?",
                js_params![id],
                |r| sql_text::get(r, 0),
            )
            .optional()
        })
        .map_err(|e| anyhow::anyhow!(crate::db::sqlite_message(&e)))?;
    Ok(match raw.flatten().and_then(|s| js::json_parse(&s).ok()) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    })
}

/// `mergeSessionState`: shallow-merge `patch` into the state bag, written as
/// `JSON.stringify` writes it (array-index keys first, JS number text).
///
/// The read and the write hold the connection once, so two merges at the
/// same time can't both read the old bag and drop each other's keys (CC
/// 2.1.317: mode switches merge alongside todo overrides and `priorPlan`).
pub fn merge_session_state(cwd: &str, id: &str, patch: Map<String, Value>) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let now = now_ms();
    db.with(|c| {
        // A malformed bag starts over, as `getSessionState` reads it as empty.
        let raw: Option<Option<String>> = c
            .query_row(
                "SELECT state FROM sessions WHERE id = ?",
                js_params![id],
                |r| sql_text::get(r, 0),
            )
            .optional()?;
        let mut current = match raw.flatten().and_then(|s| js::json_parse(&s).ok()) {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        for (k, v) in patch {
            current.insert(k, v);
        }
        // `JSON.stringify({ ...current, ...patch })`.
        let next = js_string::stringify(&Value::Object(current));
        c.execute(
            "INSERT INTO sessions(id, cwd, state, created_at, updated_at, last_seen_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               state      = excluded.state,
               updated_at = excluded.updated_at",
            js_params![id, cwd, next, now, now, now],
        )
    })?;
    Ok(())
}

/// `listIndexedSessions(cwd)`: the rows recorded for `cwd`, newest
/// `updated_at` first, from the read-only handle (one that won't open:
/// none). A failed query (a database without the `sessions` table) is an
/// error, with SQLite's message.
pub fn list_indexed_sessions(cwd: &str) -> anyhow::Result<Vec<SessionRow>> {
    let Ok(db) = open_db(cwd, Mode::ReadOnly) else {
        return Ok(vec![]);
    };
    db.with(|c| {
        let mut st = c.prepare(
            "SELECT id, cwd, title, model, created_at, updated_at, last_seen_at
             FROM sessions WHERE cwd = ? ORDER BY updated_at DESC",
        )?;
        let rows = st.query_map(js_params![cwd], |r| {
            let cell = |i| r.get_ref(i).map(Cell::read);
            Ok(SessionRow {
                id: cell(0)?,
                cwd: cell(1)?,
                title: cell(2)?,
                model: cell(3)?,
                created_at: cell(4)?,
                updated_at: cell(5)?,
                last_seen_at: cell(6)?,
            })
        })?;
        rows.collect()
    })
    .map_err(|e| anyhow::anyhow!(crate::db::sqlite_message(&e)))
}

/// The ids among `ids` that [`list_indexed_sessions`] has for `cwd`, as
/// texts; none when it fails. It names the same columns, so that it fails for
/// the same databases.
pub fn indexed_among(cwd: &str, ids: &[&str]) -> std::collections::HashSet<String> {
    let mut found = std::collections::HashSet::new();
    let Ok(db) = open_db(cwd, Mode::ReadOnly) else {
        return found;
    };
    // SQLite's limit on a statement's values is higher.
    for ids in ids.chunks(500) {
        let marks = vec!["?"; ids.len()].join(", ");
        let sql = format!(
            "SELECT id, cwd, title, model, created_at, updated_at, last_seen_at
             FROM sessions WHERE cwd = ? AND id IN ({marks})"
        );
        let texts: Vec<&str> = std::iter::once(cwd).chain(ids.iter().copied()).collect();
        let rows: rusqlite::Result<Vec<Option<String>>> = db.with(|c| {
            let mut st = c.prepare(&sql)?;
            let texts = texts.iter().map(crate::sql_text::JsText::new);
            st.query_map(rusqlite::params_from_iter(texts), |r| {
                let cell = |i| r.get_ref(i).map(Cell::read);
                Ok(match (cell(0)?, cell(1)?) {
                    (Cell::Text(id), Cell::Text(_)) => Some(id),
                    _ => None,
                })
            })?
            .collect()
        });
        match rows {
            Ok(rows) => found.extend(rows.into_iter().flatten()),
            Err(_) => return std::collections::HashSet::new(),
        }
    }
    found
}

/// Whether `cwd`'s database has a row for the session.
pub fn is_indexed(cwd: &str, id: &str) -> bool {
    open_db(cwd, Mode::ReadOnly).is_ok_and(|db| {
        let sql = "SELECT 1 FROM sessions WHERE id = ?";
        let row = |c: &rusqlite::Connection| c.query_row(sql, js_params![id], |_| Ok(()));
        db.with(|c| row(c)).is_ok()
    })
}

/// `listAllIndexedSessions(dir)`: [`list_indexed_sessions`] of `dir` (its
/// error thrown), or without one of every workspace's truthy string
/// `rootPath` in store order (their errors read as no rows). A `null`
/// workspace entry throws, as `ws.rootPath` does.
pub fn list_all_indexed_sessions(dir: Option<&str>) -> anyhow::Result<Vec<SessionRow>> {
    if let Some(dir) = dir.filter(|d| !d.is_empty()) {
        return list_indexed_sessions(dir);
    }
    let workspaces = crate::workspaces::list_raw().unwrap_or_default();
    let mut all = Vec::new();
    for ws in &workspaces {
        let root = match ws {
            Value::Null => anyhow::bail!("Cannot read properties of null (reading 'rootPath')"),
            Value::Object(m) => m.get("rootPath").filter(|v| js::truthy(v)),
            _ => None,
        };
        // `openDb` rejects a non-string root.
        if let Some(root) = root.and_then(Value::as_str) {
            all.extend(list_indexed_sessions(root).unwrap_or_default());
        }
    }
    Ok(all)
}

/// `recordSuggestedMessage` / `recordGoalMessage`. `message_uuid` and
/// `text` are the JS values the `input` route got (any type): a falsy uuid
/// records nothing, and the row binds as better-sqlite3 binds them
/// ([`sql_text::js_args`]: a number a REAL, so `7` is stored as `"7.0"`, an
/// array spread, an object as no values, so too few, and a boolean a
/// `TypeError`; S29a).
pub fn record_tagged_message(
    cwd: &str,
    goal: bool,
    session_id: &str,
    message_uuid: &Value,
    text: &Value,
) -> anyhow::Result<()> {
    if session_id.is_empty() || !js::truthy(message_uuid) {
        return Ok(());
    }
    let db = open_db(cwd, Mode::ReadWrite)?;
    let sql = if goal {
        "INSERT INTO goal_messages(session_id, message_uuid, goal_text, created_at) VALUES (?, ?, ?, ?)
         ON CONFLICT(session_id, message_uuid) DO UPDATE SET goal_text = excluded.goal_text"
    } else {
        "INSERT INTO suggested_messages(session_id, message_uuid, suggestion_text, created_at) VALUES (?, ?, ?, ?)
         ON CONFLICT(session_id, message_uuid) DO UPDATE SET suggestion_text = excluded.suggestion_text"
    };
    // `text ?? ""`
    let text = if text.is_null() {
        json!("")
    } else {
        text.clone()
    };
    let args = [
        json!(session_id),
        message_uuid.clone(),
        text,
        json!(now_ms()),
    ];
    db.with(|c| {
        let mut st = c.prepare(sql)?;
        st.execute(sql_text::js_args(&st, &args)?)
    })?;
    Ok(())
}

/// `setPromptDraft` (text + `PromptDraftImage[]` JSON); empty clears.
pub fn set_prompt_draft(
    cwd: &str,
    session_id: &str,
    text: &str,
    images: &Value,
) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let empty_images = images.as_array().is_none_or(|a| a.is_empty());
    if text.is_empty() && empty_images {
        db.with(|c| {
            c.execute(
                "DELETE FROM prompt_drafts WHERE session_id = ?",
                js_params![session_id],
            )
        })?;
        return Ok(());
    }
    db.with(|c| {
        c.execute(
            "INSERT INTO prompt_drafts(session_id, text, images, updated_at) VALUES (?, ?, ?, ?)
             ON CONFLICT(session_id) DO UPDATE SET text = excluded.text, images = excluded.images, updated_at = excluded.updated_at",
            js_params![session_id, text, images.to_string(), now_ms()],
        )
    })?;
    Ok(())
}

/// Puts a queued message (`{text, images?}`) in front of the chat's draft.
pub fn put_back_in_draft(cwd: &str, session_id: &str, message: &Value) -> anyhow::Result<()> {
    let mut text = message["text"].as_str().unwrap_or_default().to_owned();
    let mut images: Vec<Value> = Vec::new();
    for (i, image) in message["images"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let mut image = image.as_object().cloned().unwrap_or_default();
        image.insert("id".into(), json!(uuid::Uuid::new_v4().to_string()));
        image.entry("ordinal").or_insert(json!(i + 1));
        images.push(Value::Object(image));
    }
    if let Some(draft) = try_prompt_draft(cwd, session_id)? {
        let own = draft["text"].as_str().unwrap_or_default();
        if !own.is_empty() && !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(own);
        images.extend(draft["images"].as_array().into_iter().flatten().cloned());
    }
    set_prompt_draft(cwd, session_id, &text, &Value::Array(images))
}

/// `getPromptDraft` → `{text, images, updatedAt}` or `None`. Images that
/// don't match the `PromptDraftImage` shape are dropped (`parseImages`).
pub fn get_prompt_draft(cwd: &str, session_id: &str) -> Option<Value> {
    try_prompt_draft(cwd, session_id).ok().flatten()
}

fn draft_key(session_id: &str) -> String {
    format!("draft {session_id}")
}

/// [`get_prompt_draft`] for a page: a database that is there but fails is an
/// error, where the TS answers "no draft" for the page to save over the real
/// one (GF895). Until this works, [`may_replace_prompt_draft`] keeps it.
pub fn read_prompt_draft(cwd: &str, session_id: &str) -> anyhow::Result<Option<Value>> {
    let read = try_prompt_draft(cwd, session_id);
    crate::unread::note(cwd, &draft_key(session_id), read.is_ok());
    read
}

/// Whether a page may replace or clear the draft: not when it never got to
/// see one that is there.
pub fn may_replace_prompt_draft(cwd: &str, session_id: &str) -> bool {
    crate::unread::may_save(cwd, &draft_key(session_id), || {
        Ok(try_prompt_draft(cwd, session_id)?.is_none())
    })
}

fn try_prompt_draft(cwd: &str, session_id: &str) -> anyhow::Result<Option<Value>> {
    let read = open_db(cwd, Mode::ReadOnly).and_then(|db| {
        db.with(|c| {
            c.query_row(
                "SELECT text, images, updated_at FROM prompt_drafts WHERE session_id = ?",
                js_params![session_id],
                |r| Ok((sql_text::get(r, 0)?, sql_text::get(r, 1)?, r.get(2)?)),
            )
            .optional()
        })
        .map_err(|e| anyhow::anyhow!(crate::db::sqlite_message(&e)))
    });
    let row: Option<(String, String, f64)> = match read {
        Ok(row) => row,
        Err(e) if crate::open_tabs::holds_nothing(&e) || crate::open_tabs::no_database(cwd) => None,
        Err(e) => return Err(e),
    };
    let Some((text, images, updated_at)) = row else {
        return Ok(None);
    };
    let images: Vec<Value> = match serde_json::from_str::<Value>(&images) {
        Ok(Value::Array(a)) => a
            .into_iter()
            .filter(|x| {
                x.get("id").is_some_and(Value::is_string)
                    && x.get("ordinal").is_some_and(Value::is_number)
                    && x.get("data").is_some_and(Value::is_string)
                    && x.get("mediaType").is_some_and(Value::is_string)
            })
            .collect(),
        _ => vec![],
    };
    let draft = json!({"text": text, "images": images, "updatedAt": js_num(updated_at)});
    Ok(Some(draft))
}

/// `clearPromptDraft` — best-effort.
pub fn clear_prompt_draft(cwd: &str, session_id: &str) {
    let _ = try_clear_prompt_draft(cwd, session_id);
}

/// [`clear_prompt_draft`], with its error when a draft may still be there.
pub fn try_clear_prompt_draft(cwd: &str, session_id: &str) -> anyhow::Result<()> {
    let clear = open_db(cwd, Mode::ReadWrite).and_then(|db| {
        db.with(|c| {
            c.execute(
                "DELETE FROM prompt_drafts WHERE session_id = ?",
                js_params![session_id],
            )
        })
        .map_err(|e| anyhow::anyhow!(crate::db::sqlite_message(&e)))
    });
    match clear {
        Ok(_) => Ok(()),
        // There was nothing to clear.
        Err(_) if matches!(try_prompt_draft(cwd, session_id), Ok(None)) => Ok(()),
        Err(e) => Err(e),
    }
}

/// `listGoalMessageUuids` / `listSuggestedMessageUuids` — empty on any error.
pub fn list_tagged_message_uuids(cwd: &str, goal: bool, session_id: &str) -> Vec<String> {
    let Ok(db) = open_db(cwd, Mode::ReadOnly) else {
        return vec![];
    };
    let sql = if goal {
        "SELECT message_uuid FROM goal_messages WHERE session_id = ?"
    } else {
        "SELECT message_uuid FROM suggested_messages WHERE session_id = ?"
    };
    db.with(|c| {
        let mut st = c.prepare(sql)?;
        let rows = st.query_map(js_params![session_id], |r| sql_text::get::<String, _>(r, 0))?;
        rows.collect::<Result<Vec<_>, _>>()
    })
    .unwrap_or_default()
}

// ───────────────────────────── session_usage ─────────────────────────────

/// `SessionUsageTotals`. Numbers are f64 like the JS side; serialize with
/// [`UsageTotals::to_json`] so integral values print as `3`, not `3.0`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageTotals {
    pub total_cost_usd: f64,
    pub num_turns: f64,
    pub duration_ms: f64,
    pub duration_api_ms: f64,
    pub input_tokens: f64,
    pub output_tokens: f64,
    pub cache_read_input_tokens: f64,
    pub cache_creation_input_tokens: f64,
    pub model_usage: Option<Map<String, Value>>,
}

const ADDITIVE_MODEL_USAGE_FIELDS: [&str; 9] = [
    "inputTokens",
    "outputTokens",
    "thinkingTokens",
    "cacheReadInputTokens",
    "cacheCreationInputTokens",
    // SDK 0.3.311 — the 5m / 1h split of `cacheCreationInputTokens` (both
    // already counted inside it). Optional; accumulated like the parent so
    // a resumed session's per-model breakdown doesn't go last-write-wins.
    "cacheCreationEphemeral5mInputTokens",
    "cacheCreationEphemeral1hInputTokens",
    "webSearchRequests",
    "costUSD",
];

/// `mergeModelUsage`.
pub fn merge_model_usage(
    base: Option<&Map<String, Value>>,
    next: Option<&Map<String, Value>>,
) -> Option<Map<String, Value>> {
    let (base, next) = match (base, next) {
        (None, n) => return n.cloned(),
        (b, None) => return b.cloned(),
        (Some(b), Some(n)) => (b, n),
    };
    let mut out = base.clone();
    for (model, raw_next) in next {
        match (out.get(model), raw_next) {
            (Some(Value::Object(prev)), Value::Object(nx)) => {
                let mut merged = prev.clone();
                for (field, value) in nx {
                    let v = match (merged.get(field).and_then(Value::as_f64), value.as_f64()) {
                        (Some(b), Some(n))
                            if ADDITIVE_MODEL_USAGE_FIELDS.contains(&field.as_str()) =>
                        {
                            js_num(b + n)
                        }
                        _ => value.clone(),
                    };
                    merged.insert(field.clone(), v);
                }
                out.insert(model.clone(), Value::Object(merged));
            }
            _ => {
                out.insert(model.clone(), raw_next.clone());
            }
        }
    }
    Some(out)
}

impl UsageTotals {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("totalCostUsd".into(), js_num(self.total_cost_usd));
        m.insert("numTurns".into(), js_num(self.num_turns));
        m.insert("durationMs".into(), js_num(self.duration_ms));
        m.insert("durationApiMs".into(), js_num(self.duration_api_ms));
        m.insert("inputTokens".into(), js_num(self.input_tokens));
        m.insert("outputTokens".into(), js_num(self.output_tokens));
        m.insert(
            "cacheReadInputTokens".into(),
            js_num(self.cache_read_input_tokens),
        );
        m.insert(
            "cacheCreationInputTokens".into(),
            js_num(self.cache_creation_input_tokens),
        );
        if let Some(mu) = &self.model_usage {
            m.insert("modelUsage".into(), Value::Object(mu.clone()));
        }
        Value::Object(m)
    }
}

/// `SdkCumulativeUsage` (lib/server/sdk-cost-state.ts): the SDK's
/// process-cumulative counters as last seen for one CLI process — or, before
/// its first `result`, what it restored from the transcript's `cost-state`
/// checkpoint ([`crate::sdk_cost_state::last_recorded_cost_state`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SdkCumulative {
    pub total_cost_usd: f64,
    pub duration_api_ms: f64,
    pub model_usage: Option<Map<String, Value>>,
}

impl SdkCumulative {
    /// `{totalCostUsd, durationApiMs, modelUsage?}`, the TS object's shape.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("totalCostUsd".into(), js_num(self.total_cost_usd));
        m.insert("durationApiMs".into(), js_num(self.duration_api_ms));
        if let Some(mu) = &self.model_usage {
            m.insert("modelUsage".into(), Value::Object(mu.clone()));
        }
        Value::Object(m)
    }
}

/// `modelUsageDelta`: per-model counter growth from `prev` to `cur`. A
/// counter that shrank restarted, so its whole current value is new; other
/// fields are carried from `cur`. Non-object (and array) entries are skipped.
fn model_usage_delta(
    cur: &Map<String, Value>,
    prev: Option<&Map<String, Value>>,
) -> Map<String, Value> {
    let mut out = Map::new();
    for (model, raw_cur) in js::own_keys_order(cur) {
        let Value::Object(cur_entry) = raw_cur else {
            continue;
        };
        let prev_entry = prev.and_then(|p| p.get(model)).and_then(Value::as_object);
        let mut entry = Map::new();
        for (field, value) in js::own_keys_order(cur_entry) {
            let was = prev_entry
                .and_then(|p| p.get(field))
                .and_then(Value::as_f64);
            let v = match (value.as_f64(), was) {
                (Some(v), Some(was))
                    if ADDITIVE_MODEL_USAGE_FIELDS.contains(&field.as_str()) && v >= was =>
                {
                    js_num(v - was)
                }
                _ => value.clone(),
            };
            entry.insert(field.clone(), v);
        }
        out.insert(model.clone(), Value::Object(entry));
    }
    out
}

/// `foldResultIntoSessionUsage(totals, last, message)` → `(totals, last)`,
/// or `None` for a frame that carries no usage (zeroed crash/startup result,
/// empty queued-completion result).
///
/// `num_turns` and `duration_ms` are PER-TURN (summed); `total_cost_usd`,
/// `modelUsage` and `duration_api_ms` are PROCESS-CUMULATIVE (only their
/// growth since `last` is added). Only a decrease in `total_cost_usd` is a
/// reset (`/clear`, or a CLI that didn't restore the seeded checkpoint),
/// after which the whole cumulative value is new.
pub fn fold_result_into_usage(
    totals: &UsageTotals,
    last: &SdkCumulative,
    message: &Value,
) -> Option<(UsageTotals, SdkCumulative)> {
    // `typeof v === "number" && Number.isFinite(v) && v > 0 ? v : 0`
    let num = |v: Option<&Value>| {
        v.and_then(Value::as_f64)
            .filter(|f| f.is_finite() && *f > 0.0)
            .unwrap_or(0.0)
    };
    let cost = num(message.get("total_cost_usd"));
    let turns = num(message.get("num_turns"));
    let duration_ms = num(message.get("duration_ms"));
    let duration_api_ms = num(message.get("duration_api_ms"));
    let model_usage = message
        .get("modelUsage")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty());
    if cost == 0.0 && turns == 0.0 && model_usage.is_none() {
        return None;
    }

    let zero = SdkCumulative::default();
    let prev = if cost < last.total_cost_usd - 1e-9 {
        &zero
    } else {
        last
    };
    // `Math.max(0, …)`; the difference is never NaN here.
    let cost_delta = (cost - prev.total_cost_usd).max(0.0);
    let api_delta = if duration_api_ms >= prev.duration_api_ms {
        duration_api_ms - prev.duration_api_ms
    } else {
        duration_api_ms
    };

    let (mut i, mut o, mut cr, mut cc) = (0.0, 0.0, 0.0, 0.0);
    let mut delta: Option<Map<String, Value>> = None;
    if let Some(mu) = model_usage {
        let d = model_usage_delta(mu, prev.model_usage.as_ref());
        for (_, entry) in js::own_keys_order(&d) {
            i += num(entry.get("inputTokens"));
            o += num(entry.get("outputTokens"));
            cr += num(entry.get("cacheReadInputTokens"));
            cc += num(entry.get("cacheCreationInputTokens"));
        }
        delta = Some(d);
    } else if let Some(u) = message.get("usage").filter(|u| u.is_object()) {
        i = num(u.get("input_tokens"));
        o = num(u.get("output_tokens"));
        cr = num(u.get("cache_read_input_tokens"));
        cc = num(u.get("cache_creation_input_tokens"));
    }

    Some((
        UsageTotals {
            total_cost_usd: totals.total_cost_usd + cost_delta,
            num_turns: totals.num_turns + turns,
            duration_ms: totals.duration_ms + duration_ms,
            duration_api_ms: totals.duration_api_ms + api_delta,
            input_tokens: totals.input_tokens + i,
            output_tokens: totals.output_tokens + o,
            cache_read_input_tokens: totals.cache_read_input_tokens + cr,
            cache_creation_input_tokens: totals.cache_creation_input_tokens + cc,
            model_usage: merge_model_usage(totals.model_usage.as_ref(), delta.as_ref()),
        },
        SdkCumulative {
            total_cost_usd: cost,
            duration_api_ms,
            model_usage: model_usage.cloned().or_else(|| prev.model_usage.clone()),
        },
    ))
}

pub fn get_session_usage(cwd: &str, session_id: &str) -> Option<UsageTotals> {
    let db = open_db(cwd, Mode::ReadWrite).ok()?;
    db.with(|c| {
        c.query_row(
            "SELECT total_cost_usd, num_turns, duration_ms, duration_api_ms,
                    input_tokens, output_tokens, cache_read_input_tokens,
                    cache_creation_input_tokens, model_usage_json
               FROM session_usage WHERE session_id = ?",
            js_params![session_id],
            |r| {
                let mu: Option<String> = sql_text::get(r, 8)?;
                Ok(UsageTotals {
                    total_cost_usd: r.get(0)?,
                    num_turns: r.get::<_, f64>(1)?,
                    duration_ms: r.get::<_, f64>(2)?,
                    duration_api_ms: r.get::<_, f64>(3)?,
                    input_tokens: r.get::<_, f64>(4)?,
                    output_tokens: r.get::<_, f64>(5)?,
                    cache_read_input_tokens: r.get::<_, f64>(6)?,
                    cache_creation_input_tokens: r.get::<_, f64>(7)?,
                    model_usage: mu.and_then(|s| match serde_json::from_str::<Value>(&s) {
                        Ok(Value::Object(m)) => Some(m),
                        _ => None,
                    }),
                })
            },
        )
        .optional()
    })
    .ok()
    .flatten()
}

pub fn save_session_usage(cwd: &str, session_id: &str, u: &UsageTotals) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    let mu = u
        .model_usage
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    // JS `Math.round`, bound as a REAL: the INTEGER columns store it as an
    // integer when it fits (better-sqlite3 binds a JS number the same way, so
    // `1e21` stays a REAL instead of saturating, and a `-0` lands as `0`).
    let r = crate::loop_ticks_db::math_round;
    db.with(|c| {
        c.execute(
            "INSERT INTO session_usage(session_id, total_cost_usd, num_turns, duration_ms,
               duration_api_ms, input_tokens, output_tokens, cache_read_input_tokens,
               cache_creation_input_tokens, model_usage_json, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(session_id) DO UPDATE SET
               total_cost_usd = excluded.total_cost_usd,
               num_turns = excluded.num_turns,
               duration_ms = excluded.duration_ms,
               duration_api_ms = excluded.duration_api_ms,
               input_tokens = excluded.input_tokens,
               output_tokens = excluded.output_tokens,
               cache_read_input_tokens = excluded.cache_read_input_tokens,
               cache_creation_input_tokens = excluded.cache_creation_input_tokens,
               model_usage_json = excluded.model_usage_json,
               updated_at = excluded.updated_at",
            js_params![
                session_id,
                u.total_cost_usd,
                r(u.num_turns),
                r(u.duration_ms),
                r(u.duration_api_ms),
                r(u.input_tokens),
                r(u.output_tokens),
                r(u.cache_read_input_tokens),
                r(u.cache_creation_input_tokens),
                mu,
                now_ms()
            ],
        )
    })?;
    Ok(())
}

pub fn goal_event(goal: &SessionGoal) -> Value {
    json!({
        "type": "goal_changed",
        "goal": goal.goal,
        "achieved": goal.achieved,
        "summary": goal.summary,
        "setAt": goal.set_at,
        "achievedAt": goal.achieved_at,
        "endedBy": goal.ended_by,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_sums_per_turn_fields_and_adds_cumulative_growth() {
        let z = UsageTotals::default();
        let l0 = SdkCumulative::default();
        // A long turn, then a shorter one: `num_turns` drops, which is NOT a
        // reset (the old fold re-banked the whole cost here).
        let r1 = json!({"type":"result","total_cost_usd":10.0,"num_turns":40,"duration_ms":5,
                        "modelUsage":{"m":{"outputTokens":1000,"costUSD":10.0}}});
        let (t, l) = fold_result_into_usage(&z, &l0, &r1).unwrap();
        let r2 = json!({"type":"result","total_cost_usd":11.0,"num_turns":3,"duration_ms":7,
                        "modelUsage":{"m":{"outputTokens":1100,"costUSD":11.0}}});
        let (t, l) = fold_result_into_usage(&t, &l, &r2).unwrap();
        assert_eq!(t.total_cost_usd, 11.0);
        assert_eq!(t.num_turns, 43.0);
        assert_eq!(t.duration_ms, 12.0);
        assert_eq!(t.output_tokens, 1100.0);
        assert_eq!(t.model_usage.as_ref().unwrap()["m"]["costUSD"], json!(11));
        // A /clear: cumulative cost restarts, so all of it is new.
        let r3 = json!({"type":"result","total_cost_usd":0.5,"num_turns":1,
                        "modelUsage":{"m":{"outputTokens":50,"costUSD":0.5}}});
        let (t, l) = fold_result_into_usage(&t, &l, &r3).unwrap();
        assert_eq!(t.total_cost_usd, 11.5);
        assert_eq!(t.output_tokens, 1150.0);
        assert_eq!(l.total_cost_usd, 0.5);
        // A zeroed frame contributes nothing.
        assert!(
            fold_result_into_usage(&t, &l, &json!({"type":"result","duration_ms":9})).is_none()
        );
    }
}
