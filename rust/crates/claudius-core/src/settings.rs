//! Claude Code `settings.json` read/write — port of the parts of
//! `lib/server/settings.ts` the session loop needs.
//!
//! Scopes resolve exactly like `pathFor`: user → `homedir()/.claude/settings.json`
//! (NOT `$CLAUDE_CONFIG_DIR`), project → `<cwd>/.claude/settings.json`,
//! local → `<cwd>/.claude/settings.local.json`, each `path.resolve`d.
//!
//! Errors carry the TS text byte for byte: a file `JSON.parse` refuses is
//! a `SettingsParseError` with V8's message through
//! `sanitizeJsonParseReason`, and an fs failure is Node's
//! (`EACCES: permission denied, open '…'`, [`crate::node_fs`]). The file
//! is decoded as lossy UTF-8 like `readFile(path, "utf8")`, and parsed like
//! `JSON.parse`, so any JSON value is a settings value: callers see it the
//! way the TS callers do, through a spread ([`spread`]) or a property read
//! that throws on `null` ([`read_settings_js`]). A save starts from
//! [`read_for_save`], which keeps what a Rust string can't hold. Replayed against the TS in
//! `tests/settings_errors_golden.rs`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, LazyLock, Mutex, PoisonError};

use claudius_agent::js;
use serde_json::{Map, Value};

use crate::db_agents;
use crate::node_fs::{self, NodeError};
use crate::settings_load_error::{file_parse_reason_utf16, settings_save_failed_message};
use crate::{js_string, paths, safe_path, settings_patch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    User,
    Project,
    Local,
}

impl Scope {
    pub fn parse(s: &str) -> Option<Scope> {
        match s {
            "user" => Some(Scope::User),
            "project" => Some(Scope::Project),
            "local" => Some(Scope::Local),
            _ => None,
        }
    }
}

/// `pathFor(scope, cwd)`. An empty, NUL-holding or root (`/`) cwd, which
/// `pathFor` refuses, falls back to a plain join here; reads and writes
/// refuse it.
pub fn path_for(scope: Scope, project_cwd: &str) -> PathBuf {
    settings_path(scope, project_cwd).unwrap_or_else(|_| {
        let (base, child) = parts(scope, project_cwd);
        Path::new(&base).join(child)
    })
}

fn parts(scope: Scope, project_cwd: &str) -> (String, &'static str) {
    match scope {
        Scope::User => (
            paths::claude_home().to_string_lossy().into_owned(),
            "settings.json",
        ),
        Scope::Project => (project_cwd.to_owned(), ".claude/settings.json"),
        Scope::Local => (project_cwd.to_owned(), ".claude/settings.local.json"),
    }
}

/// `pathFor`: `assertWithin(base, child)` ([`safe_path`]), which refuses an
/// empty base, a NUL byte, and a base that resolves to `/` (its check is
/// for `"/" + sep`, so every child of the root "escapes"), and
/// `path.resolve`s the rest (against the process cwd if relative, with
/// `.`, `..` and repeated or trailing slashes folded).
pub fn settings_path(scope: Scope, project_cwd: &str) -> Result<PathBuf, SettingsError> {
    let (base, child) = parts(scope, project_cwd);
    safe_path::assert_within(&base, child)
        .map(PathBuf::from)
        .map_err(SettingsError::PathInjection)
}

/// What `readSettings` / `writeSettings` throw. `Display` is the JS
/// `message`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    /// `SettingsParseError`: the file exists but doesn't parse. `reason` is
    /// `sanitizeJsonParseReason(<V8's message>)`.
    #[error("{path} doesn't load: {reason}")]
    Parse { path: String, reason: String },
    /// The fs call's own error, in Node's words.
    #[error(transparent)]
    Io(#[from] NodeError),
    /// `PathInjectionError` from `pathFor`'s `assertWithin`.
    #[error("{0}")]
    PathInjection(&'static str),
    /// The project's folder is gone, and a save would make it again with only
    /// the settings in it (GF896). Or a link there leads out of
    /// the project (GF465).
    #[error("{0}")]
    NoFolder(String),
}

impl SettingsError {
    /// The thrown error's `name`.
    pub fn name(&self) -> &'static str {
        match self {
            SettingsError::Parse { .. } => "SettingsParseError",
            SettingsError::Io(_) | SettingsError::NoFolder(_) => "Error",
            SettingsError::PathInjection(_) => "PathInjectionError",
        }
    }
}

/// The `TypeError` message for reading `key` off a `null` settings value.
pub fn null_property_error(key: &str) -> String {
    format!("Cannot read properties of null (reading '{key}')")
}

/// `readSettings(scope, cwd)`'s value, with whether the file was a literal
/// `null` (a number past f64 also parses to `Value::Null`, but it's a
/// number in JS).
fn read_parsed(scope: Scope, project_cwd: &str) -> Result<(Value, bool), SettingsError> {
    read_parsed_with(scope, project_cwd, js::json_parse)
}

/// [`read_parsed`] with the text (which `JSON.parse` accepts) turned into a
/// value by `parse`.
fn read_parsed_with(
    scope: Scope,
    project_cwd: &str,
    parse: fn(&str) -> Result<Value, String>,
) -> Result<(Value, bool), SettingsError> {
    let path = settings_path(scope, project_cwd)?;
    claudius_agent::folder::test_hang(&path);
    let bytes = match node_fs::sys::read_file(&path) {
        Ok(b) => b,
        Err(e) if e.code == "ENOENT" => return Ok((Value::Object(Map::new()), false)),
        Err(e) => return Err(e.into()),
    };
    let text = String::from_utf8_lossy(&bytes);
    // CC 2.1.331 — strip one leading U+FEFF and treat a whitespace-only file
    // as `{}` (writes never emit a BOM). A malformed file still refuses.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if js::trim(text).is_empty() {
        return Ok((Value::Object(Map::new()), false));
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let parse_error = |reason: Vec<u16>| SettingsError::Parse {
        path: path.to_string_lossy().into_owned(),
        reason: char::decode_utf16(reason).filter_map(Result::ok).collect(),
    };
    if let Some(message) = js::json_parse_error_utf16(&units) {
        return Err(parse_error(file_parse_reason_utf16(&message)));
    }
    match parse(text) {
        Ok(v) => {
            let null = v.is_null()
                && text
                    .trim_start_matches([' ', '\t', '\n', '\r'])
                    .starts_with('n');
            Ok((v, null))
        }
        // Past serde_json's nesting limit (V8 has none).
        Err(message) => {
            let units: Vec<u16> = message.encode_utf16().collect();
            Err(parse_error(file_parse_reason_utf16(&units)))
        }
    }
}

/// `readSettings(scope, cwd)`: `JSON.parse` of the file (any JSON value; a
/// number past f64 is `null`, which `JSON.stringify` prints for it), `{}`
/// when it's missing (ENOENT). A file that doesn't parse is an error, never
/// `{}`, so a later write can't clobber it.
pub fn read_settings_value(scope: Scope, project_cwd: &str) -> Result<Value, SettingsError> {
    read_parsed(scope, project_cwd).map(|(v, _)| v)
}

/// `readSettings` for a caller that reads properties off the value:
/// `Ok(None)` when the file holds `null`, where `settings.x` throws
/// [`null_property_error`]. Anything else is its [`spread`], since a
/// property read off an array, string, number or boolean finds no settings
/// key.
pub fn read_settings_js(
    scope: Scope,
    project_cwd: &str,
) -> Result<Option<Map<String, Value>>, SettingsError> {
    let (value, null) = read_parsed(scope, project_cwd)?;
    Ok((!null).then(|| spread_plain(&value)))
}

/// `readSettings(scope, cwd)` and whether the file is a literal `null`. A
/// `Value::Null` that isn't one is a number past f64 (JS `±Infinity`), so
/// a caller can tell where JS throws (`settings.x`, `"x" in settings`).
pub fn read_settings_raw(scope: Scope, project_cwd: &str) -> Result<(Value, bool), SettingsError> {
    read_parsed(scope, project_cwd)
}

/// [`read_settings_raw`] for a save: what a writer changes one key of and
/// writes back. A lone surrogate (`"\ud83d"`, half an emoji) is kept as its
/// [`js_string`] stand-in, which [`write_settings_value`] writes back as the
/// escape; the other readers give U+FFFD, and a save built on one of those
/// would store it (GF482). Only for a value that goes back into the file or
/// out through [`js_string::stringify`].
pub fn read_for_save(scope: Scope, project_cwd: &str) -> Result<(Value, bool), SettingsError> {
    read_parsed_with(scope, project_cwd, js_string::parse)
}

/// [`read_settings_js`] for a save ([`read_for_save`]).
pub fn read_for_save_js(
    scope: Scope,
    project_cwd: &str,
) -> Result<Option<Map<String, Value>>, SettingsError> {
    let (value, null) = read_for_save(scope, project_cwd)?;
    Ok((!null).then(|| spread(&value)))
}

/// [`read_settings`] for a save ([`read_for_save`]).
pub fn read_for_save_map(
    scope: Scope,
    project_cwd: &str,
) -> Result<Map<String, Value>, SettingsError> {
    read_for_save(scope, project_cwd).map(|(v, _)| spread(&v))
}

/// `{ ...await readSettings(scope, cwd) }`: what TS callers that spread
/// the value build from it (`null` → `{}`).
pub fn read_settings(scope: Scope, project_cwd: &str) -> Result<Map<String, Value>, SettingsError> {
    read_parsed(scope, project_cwd).map(|(v, _)| spread_plain(&v))
}

/// [`spread`] for a value that isn't saved: a string's half of an astral
/// character is U+FFFD too.
fn spread_plain(value: &Value) -> Map<String, Value> {
    let mut m = spread(value);
    if value.is_string() {
        m.values_mut().for_each(|v| *v = js_string::lossy_value(v));
    }
    m
}

/// `{ ...value }` for a JSON value: an object's own keys, an array's
/// indices, a string's UTF-16 units (half of an astral character is its
/// [`js_string`] stand-in); nothing for the rest.
pub fn spread(value: &Value) -> Map<String, Value> {
    match value {
        Value::Object(m) => m.clone(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Value::String(s) => js_string::spread_string(s).into_iter().collect(),
        _ => Map::new(),
    }
}

static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

// ─── Per-file re-entrant settings lock (CC 2.1.330) ──────────────────────

/// One file's callers, by ticket: whose turn it is, and the next to give.
#[derive(Default)]
struct Queue {
    serving: u64,
    next: u64,
}

/// The files somebody holds or waits for (`settingsFileChains`); an entry
/// goes with its last caller.
static QUEUES: LazyLock<Mutex<HashMap<PathBuf, Queue>>> = LazyLock::new(Default::default);
/// Some file's turn moved on.
static NEXT_TURN: Condvar = Condvar::new();

thread_local! {
    /// The files this thread holds (`settingsLockHeld`).
    static HELD: RefCell<HashSet<PathBuf>> = RefCell::default();
}

/// This thread's turn on a file; dropping it, on a panic too, lets the next
/// caller in.
struct Turn(PathBuf);

impl Turn {
    fn wait(file: &Path) -> Turn {
        let mut queues = QUEUES.lock().unwrap_or_else(PoisonError::into_inner);
        let queue = queues.entry(file.to_path_buf()).or_default();
        let mine = queue.next;
        queue.next += 1;
        drop(
            NEXT_TURN
                .wait_while(queues, |q| q.get(file).is_some_and(|q| q.serving != mine))
                .unwrap_or_else(PoisonError::into_inner),
        );
        HELD.with_borrow_mut(|held| held.insert(file.to_path_buf()));
        Turn(file.to_path_buf())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        HELD.with_borrow_mut(|held| held.remove(&self.0));
        let mut queues = QUEUES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(queue) = queues.get_mut(&self.0) {
            queue.serving += 1;
            if queue.serving == queue.next {
                queues.remove(&self.0);
            }
        }
        NEXT_TURN.notify_all();
    }
}

/// `withSettingsFileLock(file, fn)`: run `f` holding `file`'s settings lock.
///
/// The one lock of a settings file or `.mcp.json`: everything that reads
/// one, changes it and writes it back does so in here, or a save landing
/// between the two is undone (GF89). First come, first served, as the TS's
/// promise chain. Re-entrant on the same thread, so a writer may call
/// another one of the same file. `f` can't await, so the lock never outlives
/// the thread that took it.
///
/// `file` is a resolved path ([`settings_path`],
/// [`crate::mcp_config::target_file`]), compared as text as in the TS: two
/// links to one file are two locks. Another Rust Claudius waits too
/// ([`crate::store_lock`]); the CLI and the TS can still write between the
/// read and the write.
pub fn with_settings_file_lock<T>(file: impl AsRef<Path>, f: impl FnOnce() -> T) -> T {
    let file = file.as_ref();
    if HELD.with_borrow(|held| held.contains(file)) {
        return f();
    }
    let _turn = Turn::wait(file);
    let _others = crate::store_lock::of_settings_file(file);
    f()
}

/// Run a read-modify-write of one scope's settings file under its lock
/// (`withSettingsLock`, CC 2.1.330).
pub fn with_settings_lock<T>(scope: Scope, project_cwd: &str, f: impl FnOnce() -> T) -> T {
    with_settings_file_lock(path_for(scope, project_cwd), f)
}

/// `writeSettings` — `JSON.stringify(next, null, 2)` + newline, atomic via
/// tmp+rename (but written in place through a symlink, preserving the
/// link), keeping the file's mode. A lone surrogate's stand-in is written as
/// its escape. Each step fails with Node's error:
/// recursive `mkdir`, the temp file's `open`, `chmod`, then `rename`; a
/// temp file left by a failed step is removed.
pub fn write_settings(
    scope: Scope,
    project_cwd: &str,
    next: &Map<String, Value>,
) -> Result<(), SettingsError> {
    write_settings_value(scope, project_cwd, &Value::Object(next.clone()))
}

/// [`write_settings`] of any JSON value (`PUT /api/settings/full` writes
/// whatever object or array it is given).
pub fn write_settings_value(
    scope: Scope,
    project_cwd: &str,
    next: &Value,
) -> Result<(), SettingsError> {
    let path = settings_path(scope, project_cwd)?;
    if scope != Scope::User
        && let Some(gone) = crate::save_guard::folder_gone(project_cwd)
    {
        return Err(SettingsError::NoFolder(gone));
    }
    // In the home folder, a project's file is the user's own.
    if scope != Scope::User
        && settings_path(Scope::User, project_cwd)? != path
        && let Some(why) = crate::real_place::outside_project(
            project_cwd,
            &path.to_string_lossy(),
            crate::real_place::Change::Content,
        )
    {
        return Err(SettingsError::NoFolder(why));
    }
    let dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
    node_fs::sys::mkdir_recursive(&dir)?;
    let mut body = js_string::stringify_pretty(next);
    body.push('\n');
    let meta = node_fs::sys::lstat(&path).ok();
    if meta.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
        node_fs::sys::write_file(&path, body.as_bytes())?;
        return Ok(());
    }
    let base = path.file_name().unwrap().to_string_lossy().into_owned();
    let tmp = dir.join(format!(
        ".{base}.tmp-{}-{}",
        std::process::id(),
        WRITE_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let res = (|| -> Result<(), NodeError> {
        let mode = crate::atomic_write::temp_mode(meta.as_ref());
        node_fs::sys::write_file_mode(&tmp, body.as_bytes(), mode)?;
        #[cfg(unix)]
        if let Some(m) = &meta {
            use std::os::unix::fs::PermissionsExt;
            node_fs::sys::chmod(&tmp, m.permissions().mode() & 0o777)?;
        }
        node_fs::sys::rename(&tmp, &path)
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// `persistModelToUserSettings` — `/model` sticks across sessions. A read
/// or write failure is logged and skipped
/// ([`try_persist_model_to_user_settings`]).
pub fn persist_model_to_user_settings(cwd: &str, model: Option<&str>) {
    persist_model_value_to_user_settings(cwd, model.map(|m| Value::String(m.to_owned())).as_ref());
}

/// [`persist_model_to_user_settings`] of the value `setModel` got as it came
/// (`POST /:id/model` hands over any JSON value, U21c1a).
pub fn persist_model_value_to_user_settings(cwd: &str, model: Option<&Value>) {
    persist_model_value_to_user_settings_with_catalog(cwd, model, None);
}

/// [`persist_model_value_to_user_settings`] with an optional session model
/// catalog so picking `"default"` keeps the saved model when the Default row
/// already resolved to it, and otherwise deletes the key (CC 2.1.329).
pub fn persist_model_value_to_user_settings_with_catalog(
    cwd: &str,
    model: Option<&Value>,
    catalog: Option<&[Value]>,
) {
    if let Err(e) = try_persist_model_value_to_user_settings_with_catalog(cwd, model, catalog) {
        tracing::error!(target: crate::log::SESSION, "[session.persistModelToUserSettings] write failed: {e}");
    }
}

/// [`try_persist_model_value_to_user_settings`] of a string id (`None`:
/// `undefined`).
pub fn try_persist_model_to_user_settings(cwd: &str, model: Option<&str>) -> Result<(), String> {
    try_persist_model_value_to_user_settings(
        cwd,
        model.map(|m| Value::String(m.to_owned())).as_ref(),
    )
}

/// The body of `persistModelToUserSettings`'s `try`: `desired = model ||
/// undefined`, so a truthy value is written as it came (`5`, `true`, `[]`,
/// `{}`) and a falsy one (`None`, `""`, `0`, `false`) removes `model`; the
/// write is skipped when `current.model === desired` (an object or array
/// never is). `Err` is what TS logs: the read or write error, or the
/// `TypeError` of reading `model` off a `null` file.
pub fn try_persist_model_value_to_user_settings(
    cwd: &str,
    model: Option<&Value>,
) -> Result<(), String> {
    try_persist_model_value_to_user_settings_with_catalog(cwd, model, None)
}

/// [`try_persist_model_value_to_user_settings`] with an optional session
/// catalog for CC 2.1.329 (`savedModelAfterPick`).
pub fn try_persist_model_value_to_user_settings_with_catalog(
    cwd: &str,
    model: Option<&Value>,
    catalog: Option<&[Value]>,
) -> Result<(), String> {
    with_settings_lock(Scope::User, cwd, || {
        let Some(mut current) = read_for_save_js(Scope::User, cwd).map_err(|e| e.to_string())?
        else {
            return Err(null_property_error("model"));
        };
        if model.and_then(Value::as_str) == Some("default") {
            let saved = current.get("model").and_then(Value::as_str);
            match crate::model_id::saved_model_after_pick(Some("default"), saved, catalog) {
                None => return Ok(()),
                Some(None) => {
                    current.shift_remove("model");
                    return write_settings(Scope::User, cwd, &current).map_err(|e| e.to_string());
                }
                Some(Some(m)) => {
                    current.insert("model".into(), Value::String(m));
                    return write_settings(Scope::User, cwd, &current).map_err(|e| e.to_string());
                }
            }
        }
        let desired = model.filter(|m| js::truthy(m));
        let unchanged = match desired {
            Some(m) => crate::workspaces::strict_eq(current.get("model"), m),
            None => !current.contains_key("model"),
        };
        if unchanged {
            return Ok(());
        }
        match desired {
            Some(m) => {
                current.insert("model".into(), m.clone());
            }
            None => {
                current.shift_remove("model");
            }
        }
        write_settings(Scope::User, cwd, &current).map_err(|e| e.to_string())
    })
}

/// Set (`Some`) or remove (`None`) `advisorModel` in the user settings file —
/// the persist half of `POST /api/sessions/:id/advisor`. Best-effort: a read
/// or write failure is logged, never fatal (the mid-session apply still
/// runs).
pub fn persist_advisor_to_user_settings(cwd: &str, advisor: Option<&str>) {
    if let Err(e) = try_persist_advisor_to_user_settings(cwd, advisor) {
        tracing::error!(target: crate::log::API, "[api/sessions/advisor] settings write failed: {e}");
    }
}

/// The advisor route's `try`: `{ ...current }` (so a `null` file reads
/// `{}`) with `advisorModel` set or removed. `Err` is what TS logs.
pub fn try_persist_advisor_to_user_settings(
    cwd: &str,
    advisor: Option<&str>,
) -> Result<(), String> {
    with_settings_lock(Scope::User, cwd, || {
        let mut current = read_for_save_map(Scope::User, cwd).map_err(|e| e.to_string())?;
        match advisor {
            Some(a) => {
                current.insert("advisorModel".into(), Value::String(a.to_owned()));
            }
            None => {
                current.shift_remove("advisorModel");
            }
        }
        write_settings(Scope::User, cwd, &current).map_err(|e| e.to_string())
    })
}

/// Drop `advisorModel` from the user settings file if it's truthy — the
/// disk half of the advisor auto-disable (`applyFlagSettings({advisorModel:
/// null})` falls back to the file, so the file must be cleared too). A
/// failed read or write, or a `null` file, is returned so the caller can
/// log it under its own TS tag (`[session.setModel]` vs
/// `[session.advisor-compat]`).
pub fn clear_user_advisor_model(cwd: &str) -> Result<(), String> {
    with_settings_lock(Scope::User, cwd, || {
        let Some(mut current) = read_for_save_js(Scope::User, cwd).map_err(|e| e.to_string())?
        else {
            return Err(null_property_error("advisorModel"));
        };
        if !current.get("advisorModel").is_some_and(js::truthy) {
            return Ok(());
        }
        current.shift_remove("advisorModel");
        write_settings(Scope::User, cwd, &current).map_err(|e| e.to_string())
    })
}

/// The session start's clear of an advisor a Fable model can't use (CC
/// 2.1.323, main's `02331e68`): the user file is read again right before
/// the write, not the copy `start()` read at its top, so a hand edit made
/// meanwhile isn't undone and a file deleted meanwhile stays deleted. Only
/// `advisorModel` goes, and only if the file still has it as an own key
/// (`Object.hasOwn`: `""` and `null` count). A file that isn't an object
/// has none; a `null` file is `Object.hasOwn`'s `TypeError`. `Err` is what
/// TS logs.
pub fn drop_user_advisor_model(cwd: &str) -> Result<(), String> {
    with_settings_lock(Scope::User, cwd, || {
        let (fresh, null) = read_for_save(Scope::User, cwd).map_err(|e| e.to_string())?;
        if null {
            return Err("Cannot convert undefined or null to object".into());
        }
        let Value::Object(mut fresh) = fresh else {
            return Ok(());
        };
        if fresh.shift_remove("advisorModel").is_none() {
            return Ok(());
        }
        write_settings(Scope::User, cwd, &fresh).map_err(|e| e.to_string())
    })
}

// ─── The settings routes' helpers (D10) ──────────────────────────────────
//
// Values here are "twins": `JSON.parse`'s value with ±Infinity kept as
// [`db_agents`]'s sentinel strings, so `x ?? {}`, `x == null` and `Set`
// membership tell Infinity apart from `null` as JS does. [`plain`] is what
// `JSON.stringify` writes for one (each sentinel as `null`).

/// `readSettings(scope, cwd)` as a twin: `{}` when the file is missing, a
/// literal `null` as `Value::Null`, ±Infinity as sentinels, a lone surrogate
/// kept as in [`read_for_save`].
pub fn read_settings_twin(scope: Scope, project_cwd: &str) -> Result<Value, SettingsError> {
    read_parsed_with(scope, project_cwd, db_agents::json_parse_js).map(|(v, _)| v)
}

/// A twin as `JSON.stringify` sees it: every ±Infinity sentinel is `null`.
pub fn plain(v: &Value) -> Value {
    match v {
        Value::Array(items) => Value::Array(items.iter().map(plain).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), plain(v))).collect()),
        v if db_agents::infinity(v).is_some() => Value::Null,
        v => v.clone(),
    }
}

/// `{ ...v }` of a twin ([`spread`]; ±Infinity is a number, so nothing).
pub fn spread_twin(v: &Value) -> Map<String, Value> {
    if db_agents::infinity(v).is_some() {
        return Map::new();
    }
    spread(v)
}

/// `{ ...(v ?? {}) }` of a property read (`None` is `undefined`).
pub fn spread_or_empty(v: Option<&Value>) -> Map<String, Value> {
    v.map_or_else(Map::new, spread_twin)
}

/// `v.key` on a `readSettings` value: `None` (`undefined`) unless it is an
/// object with that own key; a `null` file throws V8's `TypeError`. (The
/// keys read here are on no prototype.)
pub fn get_twin<'a>(v: &'a Value, key: &str) -> Result<Option<&'a Value>, UpdateError> {
    match v {
        Value::Null => Err(UpdateError::Type(null_property_error(key))),
        Value::Object(m) => Ok(m.get(key)),
        _ => Ok(None),
    }
}

/// `v ?? {}` (`None` is `undefined`).
pub fn or_empty(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(v) => v.clone(),
    }
}

/// What the settings helpers throw: [`SettingsError`] from the read or
/// write, or a `TypeError` (V8's message) reading a key off a `null` file.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error("{0}")]
    Type(String),
}

impl UpdateError {
    /// The thrown error's `name`.
    pub fn name(&self) -> &'static str {
        match self {
            UpdateError::Settings(e) => e.name(),
            UpdateError::Type(_) => "TypeError",
        }
    }
}

/// What a settings route answers for a save that didn't reach disk:
/// `NextResponse.json({ error }, { status })`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveFailure {
    pub status: u16,
    pub error: String,
}

/// `settingsSaveFailure(scope, projectCwd, err)` (CC 2.1.326, main's
/// `1267537b`): a failed read or write of a permissions / `/add-dir` save,
/// as the JSON error that names the file
/// ([`settings_save_failed_message`]). A file that doesn't load is the
/// user's to fix: 422 with its path and reason. Anything else is a 500
/// naming `pathFor(scope, projectCwd)`: an fs error with its errno code (a
/// read or write; a read-only file or folder is `EACCES`), and the
/// `TypeError` of a `null` file (or a non-iterable `remove`) with none.
/// `Err` is `pathFor`'s own refusal, which the TS throws out of its `catch`
/// (Next's empty 500).
pub fn settings_save_failure(
    scope: Scope,
    project_cwd: &str,
    err: &UpdateError,
) -> Result<SaveFailure, SettingsError> {
    if let UpdateError::Settings(SettingsError::Parse { path, reason }) = err {
        return Ok(SaveFailure {
            status: 422,
            error: settings_save_failed_message(path, Some(reason), None),
        });
    }
    if let UpdateError::Settings(SettingsError::NoFolder(gone)) = err {
        return Ok(SaveFailure {
            status: 500,
            error: gone.clone(),
        });
    }
    let code = match err {
        UpdateError::Settings(SettingsError::Io(e)) => Some(e.code.as_str()),
        _ => None,
    };
    let path = settings_path(scope, project_cwd)?;
    Ok(SaveFailure {
        status: 500,
        error: settings_save_failed_message(&path.to_string_lossy(), None, code),
    })
}

/// `{ ...current, [key]: { ...(current[key] ?? {}), ...patch } }`, written
/// to `scope` and returned (a twin).
fn patch_key(
    scope: Scope,
    project_cwd: &str,
    key: &str,
    patch: &Value,
) -> Result<Value, UpdateError> {
    with_settings_lock(scope, project_cwd, || {
        let current = read_settings_twin(scope, project_cwd)?;
        let mut inner = spread_or_empty(get_twin(&current, key)?);
        // `{...a, ...b}`: a key already there keeps its place.
        inner.extend(spread_twin(patch));
        let mut next = spread_twin(&current);
        next.insert(key.to_owned(), Value::Object(inner));
        let next = Value::Object(next);
        crate::project_grants::write(scope, project_cwd, &plain(&next))?;
        Ok(next)
    })
}

/// `updatePermissions(scope, cwd, patch)`: `patch` (an object or array)
/// spread over the scope's `permissions`.
pub fn update_permissions(
    scope: Scope,
    project_cwd: &str,
    patch: &Value,
) -> Result<Value, UpdateError> {
    patch_key(scope, project_cwd, "permissions", patch)
}

/// `updatePermissionRuleList(scope, cwd, kind, {add, remove})` (CC 2.1.323,
/// main's `02331e68`): one rule list (`kind` is `allow`, `ask` or `deny`)
/// changed by a delta against a fresh read
/// ([`settings_patch::apply_rule_delta`] on `current.permissions?.[kind]`),
/// so a rule added to the file by hand since the `/permissions` page loaded
/// isn't dropped. The list is then written by [`update_permissions`], which
/// reads the file again, as the TS does. A `null` file, or a list that isn't
/// an array, is a `TypeError`.
pub fn update_permission_rule_list(
    scope: Scope,
    project_cwd: &str,
    kind: &str,
    add: &[String],
    remove: &[String],
) -> Result<Value, UpdateError> {
    with_settings_lock(scope, project_cwd, || {
        let current = read_settings_twin(scope, project_cwd)?;
        let list = match get_twin(&current, "permissions")? {
            Some(Value::Object(p)) => p.get(kind),
            _ => None,
        };
        let list =
            settings_patch::apply_rule_delta(list, add, remove).map_err(UpdateError::Type)?;
        let mut patch = Map::new();
        patch.insert(kind.to_owned(), Value::Array(list));
        update_permissions(scope, project_cwd, &Value::Object(patch))
    })
}

/// `updateAutoMode(cwd, patch)`: `patch` spread over the user scope's
/// `autoMode` (upstream reads it from `~/.claude/settings.json` only).
///
/// `base`, which is optional (GF220), has the values the sender
/// started from. A list in both then changes the file's by what the sender
/// added and removed, so a rule someone else added meanwhile stays.
pub fn update_auto_mode(
    project_cwd: &str,
    patch: &Value,
    base: Option<&Value>,
) -> Result<Value, UpdateError> {
    with_settings_lock(Scope::User, project_cwd, || {
        let Some(base) = base.and_then(Value::as_object) else {
            return patch_key(Scope::User, project_cwd, "autoMode", patch);
        };
        let current = read_settings_twin(Scope::User, project_cwd)?;
        let now = get_twin(&current, "autoMode")?;
        let mut patch = spread_twin(patch);
        for (key, next) in &mut patch {
            let lists = (now.and_then(|n| n.get(key)), base.get(key), &*next);
            if let (Some(Value::Array(now)), Some(Value::Array(base)), Value::Array(wanted)) = lists
                && !now.is_empty()
                && now != base
            {
                let gone = |v: &&Value| !base.contains(v) || wanted.contains(v);
                let added = wanted.iter().filter(|v| !base.contains(v));
                let mut merged: Vec<Value> = now.iter().filter(gone).cloned().collect();
                for v in added {
                    if !merged.contains(v) {
                        merged.push(v.clone());
                    }
                }
                *next = Value::Array(merged);
            }
        }
        patch_key(Scope::User, project_cwd, "autoMode", &Value::Object(patch))
    })
}

/// `resetAutoMode(cwd)`: drop the user scope's `autoMode` key, writing only
/// when `current.autoMode !== undefined`.
pub fn reset_auto_mode(project_cwd: &str) -> Result<Value, UpdateError> {
    with_settings_lock(Scope::User, project_cwd, || {
        let current = read_settings_twin(Scope::User, project_cwd)?;
        if get_twin(&current, "autoMode")?.is_none() {
            return Ok(current);
        }
        let mut next = spread_twin(&current);
        next.shift_remove("autoMode");
        let next = Value::Object(next);
        write_settings_value(Scope::User, project_cwd, &plain(&next))?;
        Ok(next)
    })
}

/// The SDK's four `skillOverrides[name]` literals.
pub const SKILL_OVERRIDE_VALUES: [&str; 4] = ["on", "name-only", "user-invocable-only", "off"];

/// `isSkillOverrideValue(v)`.
pub fn is_skill_override_value(v: Option<&Value>) -> bool {
    v.and_then(Value::as_str)
        .is_some_and(|s| SKILL_OVERRIDE_VALUES.contains(&s))
}

/// `updateSkillOverride(cwd, name, value)` in the project scope: `"on"`
/// deletes the name's entry, anything else sets it (`overrides[name] =
/// value`, where a `__proto__` that isn't an own key runs the prototype
/// setter and adds nothing); an emptied `skillOverrides` is dropped.
pub fn update_skill_override(
    project_cwd: &str,
    name: &str,
    value: &str,
) -> Result<Value, UpdateError> {
    with_settings_lock(Scope::Project, project_cwd, || {
        let current = read_settings_twin(Scope::Project, project_cwd)?;
        let mut overrides = spread_or_empty(get_twin(&current, "skillOverrides")?);
        if value == "on" {
            overrides.shift_remove(name);
        } else if name != "__proto__" || overrides.contains_key(name) {
            overrides.insert(name.to_owned(), Value::String(value.to_owned()));
        }
        let mut next = spread_twin(&current);
        if overrides.is_empty() {
            next.shift_remove("skillOverrides");
        } else {
            next.insert("skillOverrides".into(), Value::Object(overrides));
        }
        let next = Value::Object(next);
        write_settings_value(Scope::Project, project_cwd, &plain(&next))?;
        Ok(next)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spreads_like_js() {
        let s = |v: Value| Value::Object(spread(&v));
        assert_eq!(s(json!({"a": 1})), json!({"a": 1}));
        assert_eq!(s(json!([1, {"b": 2}])), json!({"0": 1, "1": {"b": 2}}));
        assert_eq!(
            s(json!("a\u{e9}\u{1f600}")),
            json!({
                "0": "a",
                "1": "\u{e9}",
                "2": js_string::lone(0xd83d).to_string(),
                "3": js_string::lone(0xde00).to_string(),
            })
        );
        for v in [json!(null), json!(5), json!(true), json!(""), json!([])] {
            assert_eq!(s(v), json!({}));
        }
    }

    #[test]
    fn twins_read_like_js() {
        let twin = |t: &str| db_agents::json_parse(t).unwrap();
        let inf = twin("1e400");
        assert_eq!(
            plain(&twin(r#"{"a":[1e400,-1e400,null,"x"],"b":{"c":1e400}}"#)),
            json!({"a": [null, null, null, "x"], "b": {"c": null}})
        );
        assert_eq!(spread_twin(&inf), Map::new());
        assert_eq!(
            Value::Object(spread_twin(&json!("ab"))),
            json!({"0": "a", "1": "b"})
        );
        assert_eq!(spread_or_empty(None), Map::new());
        assert_eq!(spread_or_empty(Some(&json!(null))), Map::new());
        assert_eq!(or_empty(Some(&inf)), inf);
        assert_eq!(or_empty(Some(&json!(null))), json!({}));
        assert_eq!(or_empty(None), json!({}));
        assert_eq!(or_empty(Some(&json!(false))), json!(false));
        assert!(matches!(
            get_twin(&json!(null), "k"),
            Err(UpdateError::Type(m)) if m == "Cannot read properties of null (reading 'k')"
        ));
        assert_eq!(get_twin(&json!({"k": 1}), "k").unwrap(), Some(&json!(1)));
        for v in [json!("k"), json!(["k"]), json!(1), inf] {
            assert_eq!(get_twin(&v, "k").unwrap(), None);
        }
        assert_eq!(UpdateError::Type(String::new()).name(), "TypeError");
        for v in SKILL_OVERRIDE_VALUES {
            assert!(is_skill_override_value(Some(&json!(v))));
        }
        for v in [json!("ON"), json!(""), json!(null), json!(["on"])] {
            assert!(!is_skill_override_value(Some(&v)));
        }
        assert!(!is_skill_override_value(None));
    }

    /// `settingsSaveFailure` (settings.ts:611): 422 for a file that doesn't
    /// load (its own path), else a 500 naming `pathFor` with the errno code
    /// if there is one; `pathFor`'s refusal is thrown on.
    #[test]
    fn save_failures_pick_the_status_and_name_the_file() {
        let io = |code: &str| {
            UpdateError::Settings(SettingsError::Io(NodeError {
                code: code.into(),
                errno: -13,
                syscall: "open",
                path: Some("/w/.claude/.settings.json.tmp-1-0".into()),
                dest: None,
                message: format!("{code}: x, open '/w/.claude/.settings.json.tmp-1-0'"),
            }))
        };
        let parse = UpdateError::Settings(SettingsError::Parse {
            path: "/elsewhere/settings.json".into(),
            reason: "Unexpected end of JSON input".into(),
        });
        let fail = |scope, cwd: &str, e: &UpdateError| settings_save_failure(scope, cwd, e);
        assert_eq!(
            fail(Scope::Project, "/w", &parse),
            Ok(SaveFailure {
                status: 422,
                error: "Not saved: /elsewhere/settings.json doesn't load (Unexpected end of JSON input). Fix the file, then try again. It was not changed.".into(),
            })
        );
        assert_eq!(
            fail(Scope::Local, "/w", &io("EACCES")),
            Ok(SaveFailure {
                status: 500,
                error: "Not saved: couldn't write /w/.claude/settings.local.json \u{2014} permission denied (EACCES).".into(),
            })
        );
        assert_eq!(
            fail(Scope::Project, "/w/", &io("ELOOP")).map(|f| f.error),
            Ok("Not saved: couldn't write /w/.claude/settings.json \u{2014} ELOOP.".into())
        );
        let typed = UpdateError::Type(null_property_error("permissions"));
        assert_eq!(
            fail(Scope::Project, "/w", &typed),
            Ok(SaveFailure {
                status: 500,
                error: "Not saved: couldn't update /w/.claude/settings.json.".into(),
            })
        );
        // A refused cwd: the read threw `PathInjectionError`, and so does the
        // `pathFor` in the `catch`.
        let refused =
            UpdateError::Settings(SettingsError::PathInjection("path escapes base directory"));
        assert_eq!(
            fail(Scope::Project, "/", &refused),
            Err(SettingsError::PathInjection("path escapes base directory"))
        );
        assert_eq!(
            fail(Scope::Local, "", &io("EACCES")),
            Err(SettingsError::PathInjection("invalid base path"))
        );
        // The parse case never looks at the cwd.
        assert_eq!(fail(Scope::Project, "", &parse).map(|f| f.status), Ok(422));
    }

    #[test]
    fn refuses_what_assert_within_refuses() {
        assert_eq!(
            settings_path(Scope::Project, ""),
            Err(SettingsError::PathInjection("invalid base path"))
        );
        assert_eq!(
            settings_path(Scope::Local, "/a\0b"),
            Err(SettingsError::PathInjection("null byte in path"))
        );
        assert_eq!(
            settings_path(Scope::Local, "/a//b/./c/../"),
            Ok(PathBuf::from("/a/b/.claude/settings.local.json"))
        );
        // `"/.claude/settings.json".startsWith("/" + sep)` is false.
        for root in ["/", "//", "/.", "/a/.."] {
            assert_eq!(
                settings_path(Scope::Project, root),
                Err(SettingsError::PathInjection("path escapes base directory"))
            );
        }
        assert_eq!(
            path_for(Scope::Project, "/").to_str(),
            Some("/.claude/settings.json")
        );
        assert_eq!(
            path_for(Scope::Project, "").to_str(),
            Some(".claude/settings.json")
        );
        assert_eq!(
            SettingsError::PathInjection("x").name(),
            "PathInjectionError"
        );
    }

    #[test]
    fn bom_and_empty_settings_read_as_valid() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().to_str().unwrap();
        let file = path_for(Scope::Project, cwd);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();

        // Empty file reads as {}.
        std::fs::write(&file, "").unwrap();
        assert_eq!(read_settings_value(Scope::Project, cwd).unwrap(), json!({}));

        // Whitespace-only file reads as {}.
        std::fs::write(&file, "  \n\t\r\n  ").unwrap();
        assert_eq!(read_settings_value(Scope::Project, cwd).unwrap(), json!({}));

        // Single UTF-8 BOM + whitespace reads as {}.
        std::fs::write(&file, "\u{feff} \n").unwrap();
        assert_eq!(read_settings_value(Scope::Project, cwd).unwrap(), json!({}));

        // Single UTF-8 BOM + JSON object parses cleanly.
        std::fs::write(&file, "\u{feff}{\"model\":\"opus\"}\n").unwrap();
        assert_eq!(
            read_settings_value(Scope::Project, cwd).unwrap(),
            json!({"model": "opus"})
        );

        // Two leading BOMs + JSON still refuses (only one BOM is stripped).
        std::fs::write(&file, "\u{feff}\u{feff}{}").unwrap();
        assert!(matches!(
            read_settings_value(Scope::Project, cwd),
            Err(SettingsError::Parse { .. })
        ));

        // Malformed JSON still refuses.
        std::fs::write(&file, "\u{feff}{ \"model\": ").unwrap();
        assert!(matches!(
            read_settings_value(Scope::Project, cwd),
            Err(SettingsError::Parse { .. })
        ));
    }

    #[test]
    fn settings_lock_serializes_concurrent_writes_and_is_reentrant() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().to_string_lossy().into_owned();

        // Re-entrant nested hold on the same thread must not deadlock.
        let nested = with_settings_lock(Scope::Project, &cwd, || {
            update_permission_rule_list(
                Scope::Project,
                &cwd,
                "deny",
                &["Read(./secret)".into()],
                &[],
            )
            .unwrap();
            with_settings_lock(Scope::Project, &cwd, || {
                read_settings(Scope::Project, &cwd).unwrap()
            })
        });
        assert_eq!(nested["permissions"]["deny"], json!(["Read(./secret)"]));

        // A panic inside the lock releases it cleanly for the next caller.
        let lock_key = dir.path().join("panic-lock");
        let panicked = std::panic::catch_unwind(|| {
            with_settings_file_lock(&lock_key, || {
                panic!("boom");
            });
        });
        assert!(panicked.is_err());
        let after = with_settings_file_lock(&lock_key, || "next");
        assert_eq!(after, "next");

        // Concurrent rule-list updates from 12 threads must not lose any entry.
        const N: usize = 12;
        std::thread::scope(|s| {
            for i in 0..N {
                let cwd = cwd.clone();
                s.spawn(move || {
                    update_permission_rule_list(
                        Scope::Project,
                        &cwd,
                        "allow",
                        &[format!("Bash(echo {i})")],
                        &[],
                    )
                    .unwrap();
                });
            }
        });
        let allow = read_settings(Scope::Project, &cwd).unwrap()["permissions"]["allow"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(allow.len(), N);
        for i in 0..N {
            assert!(
                allow.contains(&json!(format!("Bash(echo {i})"))),
                "missing rule {i} in {allow:?}"
            );
        }
    }

    /// First come, first served, as the TS's chain: of two saves of one key,
    /// the later one wins. The queue goes with its last caller.
    #[test]
    fn settings_lock_serves_callers_in_order() {
        const N: u64 = 6;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let queued = || QUEUES.lock().unwrap().get(&file).map(|q| q.next);
        let served = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            with_settings_file_lock(&file, || {
                for i in 0..N {
                    let (file, served) = (&file, &served);
                    s.spawn(move || {
                        with_settings_file_lock(file, || served.lock().unwrap().push(i));
                    });
                    // The next one comes once this one is in the queue.
                    while queued() < Some(i + 2) {
                        std::thread::yield_now();
                    }
                }
                // Another file, and this one again, don't wait.
                with_settings_file_lock(dir.path().join("other.json"), || {
                    with_settings_file_lock(&file, || assert!(served.lock().unwrap().is_empty()));
                });
            });
        });
        assert_eq!(*served.lock().unwrap(), (0..N).collect::<Vec<_>>());
        assert_eq!(queued(), None);
    }
}
