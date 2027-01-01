//! The per-cwd tab strip: port of `lib/server/open-tabs-db.ts`, behind
//! `GET/PUT /api/sessions/open-tabs`.
//!
//! Four keys of the per-cwd `ui_state` table (migration 003), each value a
//! JSON text: `open_tabs` (the strip's session ids, in order), `pinned_tabs`
//! (the pinned subset), `active_tab` (the last-active id) and
//! `tab_label_max_width` (px, clamped to [60, 600]).
//!
//! Reads open the DB read-only, so they never create the file (only its
//! project dir, as `openDb`'s `mkdir` does) or migrate it, and every failure
//! (no DB, a file that isn't one or isn't in WAL mode, no table, no row, a
//! value that doesn't parse or has the wrong type) reads as the default.
//! The value is taken as better-sqlite3 hands it to JS and `JSON.parse`
//! coerces it: a falsy one (`""`, `0`, `0.0`, NULL in a typeless table)
//! is no value; a number is parsed from its JS text (`1e21` → `"1e+21"`,
//! Infinity → `"Infinity"`, which doesn't parse); a BLOB from its UTF-8
//! text. Writes open it read-write (creating and migrating it) and upsert
//! with the TS statement, so a table another writer made without a unique
//! key fails the same way. Ids are JS strings ([`js_string`]): a lone
//! surrogate is read, stored and bound as TS does.

use claudius_agent::js;
use rusqlite::OptionalExtension;
use rusqlite::types::ValueRef;
use serde_json::Value;

use crate::db::{Mode, open_db};
use crate::loop_ticks_db::math_round;
use crate::{js_params, js_string};

const KEY: &str = "open_tabs";
const ACTIVE_KEY: &str = "active_tab";
const PINNED_KEY: &str = "pinned_tabs";
const TAB_LABEL_MAX_WIDTH_KEY: &str = "tab_label_max_width";

/// Bounds for the tab-label max width (px). The UI mirrors them.
pub const TAB_LABEL_MIN: f64 = 60.0;
pub const TAB_LABEL_MAX: f64 = 600.0;
pub const TAB_LABEL_DEFAULT: f64 = 180.0;

/// The most ids a strip (or the pinned set) keeps.
pub const MAX_TABS: usize = 200;

/// `String(v)` for the value better-sqlite3 returns, which is what
/// `JSON.parse(v)` parses; `None` when `v` is falsy (`!row?.value`).
fn parse_text(v: ValueRef) -> Option<String> {
    match v {
        ValueRef::Null => None,
        ValueRef::Integer(0) => None,
        // A JS number: past 2^53 it rounds.
        ValueRef::Integer(n) => Some(js::number_to_string(n as f64)),
        // `-0.0` too (SQLite stores NaN as NULL).
        ValueRef::Real(0.0) => None,
        ValueRef::Real(f) if f.is_infinite() => {
            Some(if f > 0.0 { "Infinity" } else { "-Infinity" }.into())
        }
        ValueRef::Real(f) => Some(js::number_to_string(f)),
        ValueRef::Text([]) => None,
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        // A `Buffer`, truthy even when empty; `String(buffer)` is its UTF-8.
        ValueRef::Blob(b) => Some(String::from_utf8_lossy(b).into_owned()),
    }
}

/// `JSON.parse(row.value)` for `key`'s row, or `None` where the TS returns
/// its default first (no DB, a query that throws, no row, a falsy value) or
/// the parse throws. A lone-surrogate escape (which `JSON.stringify` writes
/// for one) reads as its [`js_string`] stand-in, so it is written back as
/// the same escape.
fn read_parsed(cwd: &str, key: &str) -> Option<Value> {
    try_read(cwd, key).ok().flatten()
}

/// Whether a database error says that nothing was ever saved: no such table,
/// or a file outside WAL mode, until a write switches it.
pub(crate) fn holds_nothing(e: &anyhow::Error) -> bool {
    let e = e.to_string();
    e.starts_with("no such table") || e.contains("readonly database")
}

/// Whether `cwd` has no database. One that can't be looked at isn't none.
pub(crate) fn no_database(cwd: &str) -> bool {
    std::fs::symlink_metadata(crate::paths::db_path(cwd))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// [`read_parsed`], where a database that is there but fails (damaged, held,
/// out of file handles) is an error: the TS answers "none" then, which a page
/// would save over the real ones (GF145, GF895).
fn try_read(cwd: &str, key: &str) -> anyhow::Result<Option<Value>> {
    let read = open_db(cwd, Mode::ReadOnly).and_then(|db| {
        db.with(|c| {
            c.query_row(
                "SELECT value FROM ui_state WHERE key = ?",
                js_params![key],
                |r| Ok(parse_text(r.get_ref(0)?)),
            )
            .optional()
        })
        .map_err(|e| anyhow::anyhow!(crate::db::sqlite_message(&e)))
    });
    match read {
        Ok(text) => Ok(text.flatten().and_then(|t| js_string::parse(&t).ok())),
        Err(e) if holds_nothing(&e) || no_database(cwd) => Ok(None),
        Err(e) => Err(e),
    }
}

/// What a page shows of a saved strip.
pub struct SavedTabs {
    pub open: Vec<String>,
    pub active: Option<String>,
    pub label_max_width: Option<f64>,
    pub pinned: Vec<String>,
}

const STRIP: &str = "tabs";

/// The four getters, for a page: an error is not an empty strip, and until
/// this works, [`may_replace`] keeps what is saved.
pub fn read_saved(cwd: &str) -> anyhow::Result<SavedTabs> {
    let read = || {
        Ok(SavedTabs {
            open: strings_of(try_read(cwd, KEY)?),
            active: active_of(try_read(cwd, ACTIVE_KEY)?),
            label_max_width: width_of(try_read(cwd, TAB_LABEL_MAX_WIDTH_KEY)?),
            pinned: strings_of(try_read(cwd, PINNED_KEY)?),
        })
    };
    let saved = read();
    crate::unread::note(cwd, STRIP, saved.is_ok());
    saved
}

/// Whether a page may save `open` and `pinned` (each `None` when it doesn't)
/// after a read that failed: only when no saved id is lost.
pub fn may_replace(cwd: &str, open: Option<&[&str]>, pinned: Option<&[&str]>) -> bool {
    crate::unread::may_save(cwd, STRIP, || {
        let kept = |saved: Vec<String>, new: Option<&[&str]>| match new {
            Some(new) => saved.iter().all(|id| new.contains(&id.as_str())),
            None => saved.is_empty(),
        };
        Ok(kept(strings_of(try_read(cwd, KEY)?), open)
            && kept(strings_of(try_read(cwd, PINNED_KEY)?), pinned))
    })
}

/// The string items of a parsed array, in order, duplicates kept.
fn strings_of(v: Option<Value>) -> Vec<String> {
    match v {
        Some(Value::Array(items)) => items
            .into_iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `getOpenTabs(cwd)`: the strip's ids, as stored.
pub fn get_open_tabs(cwd: &str) -> Vec<String> {
    strings_of(read_parsed(cwd, KEY))
}

/// `getPinnedTabs(cwd)`.
pub fn get_pinned_tabs(cwd: &str) -> Vec<String> {
    strings_of(read_parsed(cwd, PINNED_KEY))
}

/// `getActiveTab(cwd)`: the stored id when it parses to a string (`""`
/// included).
pub fn get_active_tab(cwd: &str) -> Option<String> {
    active_of(read_parsed(cwd, ACTIVE_KEY))
}

fn active_of(v: Option<Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

/// `getTabLabelMaxWidth(cwd)`: a stored finite number, clamped; `None`
/// when nothing usable is saved.
pub fn get_tab_label_max_width(cwd: &str) -> Option<f64> {
    width_of(read_parsed(cwd, TAB_LABEL_MAX_WIDTH_KEY))
}

fn width_of(v: Option<Value>) -> Option<f64> {
    // `JSON.parse` reads an overflowing literal as ±Infinity, which isn't
    // finite; `json_parse` reads it as `null`, which isn't a number either.
    v?.as_f64().map(clamp_label_width)
}

/// `clampLabelWidth`: `Math.round`, then into [60, 600]; not finite → 180.
pub fn clamp_label_width(n: f64) -> f64 {
    if !n.is_finite() {
        return TAB_LABEL_DEFAULT;
    }
    TAB_LABEL_MAX.min(TAB_LABEL_MIN.max(math_round(n)))
}

/// The setters' sanitize step: dedupe in order (first wins), then at most
/// [`MAX_TABS`].
pub fn sanitize_ids<S: AsRef<str>>(ids: &[S]) -> Vec<&str> {
    let mut seen = std::collections::HashSet::new();
    let mut cleaned = Vec::new();
    for v in ids {
        let v = v.as_ref();
        if !seen.insert(v) {
            continue;
        }
        cleaned.push(v);
        if cleaned.len() >= MAX_TABS {
            break;
        }
    }
    cleaned
}

/// The other registered folders whose data is in `cwd`'s database: their paths
/// differ from it only in characters the database's folder name doesn't keep
/// (GF714).
pub fn sharing_data(cwd: &str) -> Vec<String> {
    let file = crate::paths::db_path(cwd);
    let all = crate::workspaces::list().unwrap_or_default();
    let roots = all.into_iter().map(|ws| ws.root_path);
    roots
        .filter(|root| !root.is_empty() && root != cwd && crate::paths::db_path(root) == file)
        .collect()
}

/// `ids`, as `cwd`'s page saves them, and those of `saved` that are chats of a
/// folder [`sharing_data`]: the page isn't shown them, so it leaves them out.
fn with_the_others(cwd: &str, ids: &[&str], saved: fn(&str) -> Vec<String>) -> Vec<String> {
    let mut all: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
    for root in sharing_data(cwd) {
        let saved = saved(cwd);
        let want: Vec<&str> = saved.iter().map(String::as_str).collect();
        let theirs = crate::sessions_db::indexed_among(&root, &want);
        all.extend(saved.into_iter().filter(|id| theirs.contains(id)));
    }
    all
}

/// [`set_open_tabs`] of what `cwd`'s page shows.
pub fn save_open_tabs(cwd: &str, ids: &[&str]) -> anyhow::Result<()> {
    set_open_tabs(cwd, &with_the_others(cwd, ids, get_open_tabs))
}

/// [`set_pinned_tabs`] of what `cwd`'s page shows.
pub fn save_pinned_tabs(cwd: &str, ids: &[&str]) -> anyhow::Result<()> {
    set_pinned_tabs(cwd, &with_the_others(cwd, ids, get_pinned_tabs))
}

/// The TS upsert on the read-write handle.
fn upsert(cwd: &str, key: &str, value: &str) -> anyhow::Result<()> {
    let db = open_db(cwd, Mode::ReadWrite)?;
    db.with(|c| {
        c.execute(
            "INSERT INTO ui_state(key, value) VALUES(?, ?)
     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            js_params![key, value],
        )
    })?;
    Ok(())
}

fn json_ids(ids: &[&str]) -> String {
    js_string::stringify(&Value::Array(
        ids.iter().map(|s| Value::String((*s).to_owned())).collect(),
    ))
}

/// `setOpenTabs(cwd, ids)`: [`sanitize_ids`], stored as `JSON.stringify`.
pub fn set_open_tabs<S: AsRef<str>>(cwd: &str, ids: &[S]) -> anyhow::Result<()> {
    let cleaned = sanitize_ids(ids);
    upsert(cwd, KEY, &json_ids(&cleaned))
}

/// `setPinnedTabs(cwd, ids)`.
pub fn set_pinned_tabs<S: AsRef<str>>(cwd: &str, ids: &[S]) -> anyhow::Result<()> {
    let cleaned = sanitize_ids(ids);
    upsert(cwd, PINNED_KEY, &json_ids(&cleaned))
}

/// `setActiveTab(cwd, id)`: `None` deletes the row.
pub fn set_active_tab(cwd: &str, id: Option<&str>) -> anyhow::Result<()> {
    let Some(id) = id else {
        let db = open_db(cwd, Mode::ReadWrite)?;
        db.with(|c| c.execute("DELETE FROM ui_state WHERE key = ?", js_params![ACTIVE_KEY]))?;
        return Ok(());
    };
    upsert(
        cwd,
        ACTIVE_KEY,
        &js_string::stringify(&Value::String(id.to_owned())),
    )
}

/// `setTabLabelMaxWidth(cwd, width)`: the clamped width as its JS text.
pub fn set_tab_label_max_width(cwd: &str, width: f64) -> anyhow::Result<()> {
    let v = clamp_label_width(width);
    upsert(cwd, TAB_LABEL_MAX_WIDTH_KEY, &js::number_to_string(v))
}

/// How many databases [`foreign_tab_ids`] reads at the same time.
const READERS: usize = 8;

/// `foreignTabIds(cwd, ids)`: saved tab ids that are sessions of a *different*
/// registered workspace.
///
/// Heals strips an older build contaminated when the strip followed the shared
/// cookie. Only ids positively indexed under another workspace's root are
/// returned; unknown or brand-new ids are never dropped. The databases are
/// read side by side: one that is held delays the answer once, not the others.
pub fn foreign_tab_ids<S: AsRef<str>>(cwd: &str, ids: &[S]) -> std::collections::HashSet<String> {
    let mut foreign = std::collections::HashSet::new();
    if ids.is_empty() {
        return foreign;
    }
    let want: std::collections::HashSet<&str> = ids.iter().map(AsRef::as_ref).collect();
    let want: Vec<&str> = want.into_iter().collect();
    let workspaces = crate::workspaces::list().unwrap_or_default();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    seen.insert(cwd.to_owned());
    let roots: Vec<String> = workspaces
        .into_iter()
        .map(|ws| ws.root_path)
        .filter(|root| !root.is_empty() && seen.insert(root.clone()))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let read = || {
        let mut found = Vec::new();
        while let Some(root) = roots.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            found.extend(crate::sessions_db::indexed_among(root, &want));
        }
        found
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..roots.len().min(READERS))
            .map(|_| s.spawn(read))
            .collect();
        for t in threads {
            let found = t.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            foreign.extend(found);
        }
    });
    foreign
}

/// `removeSessionFromSavedTabs(id)` (CC 2.1.314): a deleted session left in a
/// saved strip was resumed (as the active tab) on the next chat boot, which
/// indexed it again as a live, almost empty entry. Drops `id` from every
/// known workspace's open, pinned and active tabs.
///
/// The workspaces Claudius knows ([`crate::workspaces::list_raw`]), a falsy,
/// non-string or seen root skipped (the getters read nothing for a
/// non-string one); the reads never create a database. A strip holding `id`
/// is written back without it ([`set_open_tabs`] / [`set_pinned_tabs`],
/// which dedupe and cap), an active `id` is cleared; one workspace's write
/// failing stops only that workspace. Returns how many workspaces changed.
/// `Err` is the TS throw on a `null` store entry (the route ignores it).
pub fn remove_session_from_saved_tabs(id: &str) -> Result<u64, String> {
    if id.is_empty() {
        return Ok(0);
    }
    let workspaces = crate::workspaces::list_raw().unwrap_or_default();
    let mut changed = 0u64;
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
        let (open, pinned, active) = (
            get_open_tabs(root),
            get_pinned_tabs(root),
            get_active_tab(root),
        );
        let without =
            |ids: &[String]| -> Vec<String> { ids.iter().filter(|t| *t != id).cloned().collect() };
        // `try { … } catch {}` around the three writes, in order.
        let step = || -> anyhow::Result<bool> {
            let mut hit = false;
            if open.iter().any(|t| t == id) {
                set_open_tabs(root, &without(&open))?;
                hit = true;
            }
            if pinned.iter().any(|t| t == id) {
                set_pinned_tabs(root, &without(&pinned))?;
                hit = true;
            }
            if active.as_deref() == Some(id) {
                set_active_tab(root, None)?;
                hit = true;
            }
            Ok(hit)
        };
        if step().unwrap_or(false) {
            changed += 1;
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falsy_values_never_parse() {
        assert_eq!(parse_text(ValueRef::Null), None);
        assert_eq!(parse_text(ValueRef::Integer(0)), None);
        assert_eq!(parse_text(ValueRef::Real(-0.0)), None);
        assert_eq!(parse_text(ValueRef::Text(b"")), None);
        assert_eq!(parse_text(ValueRef::Blob(b"")).as_deref(), Some(""));
        assert_eq!(parse_text(ValueRef::Real(1e21)).as_deref(), Some("1e+21"));
        assert_eq!(
            parse_text(ValueRef::Real(f64::NEG_INFINITY)).as_deref(),
            Some("-Infinity")
        );
        assert_eq!(
            parse_text(ValueRef::Integer(9_007_199_254_740_993)).as_deref(),
            Some("9007199254740992")
        );
    }

    #[test]
    fn sanitize_dedupes_then_caps() {
        let ids: Vec<String> = (0..250).map(|i| format!("{}", i % 230)).collect();
        let got = sanitize_ids(&ids);
        assert_eq!(got.len(), MAX_TABS);
        assert_eq!(got[199], "199");
        assert_eq!(sanitize_ids(&["a", "b", "a", "", ""]), ["a", "b", ""]);
    }

    #[test]
    fn clamp_rounds_like_math_round() {
        assert_eq!(clamp_label_width(f64::NAN), 180.0);
        assert_eq!(clamp_label_width(59.5), 60.0);
        assert_eq!(clamp_label_width(60.5), 61.0);
        assert_eq!(clamp_label_width(599.4999999999999), 599.0);
        assert_eq!(clamp_label_width(599.5), 600.0);
        assert_eq!(clamp_label_width(-1e308), 60.0);
    }
}
