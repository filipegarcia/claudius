//! `lib/server/settings-import.ts`: the resumable importer behind
//! `POST /api/settings/import`, `GET`/`DELETE /api/settings/import/:id` and
//! `POST /api/settings/import/:id/resolve`.
//!
//! The pipeline is driven by a session file under
//! `~/.claude/.claudius/imports/<importId>.json`
//! (`JSON.stringify(session, null, 2)` + a newline, written tmp + rename):
//! step 0 merges the four system files (and restores bundled
//! customizations), then each workspace is committed in turn. A hazard
//! (`missing_root`, `not_a_directory`, `id_collision`, `path_collision`)
//! pauses until the caller's decision arrives. Every question is asked
//! before the first write ([`open_question`]; the TS writes up to each one),
//! so a cancelled import leaves every file as it was (GF698). The file is
//! removed on `done`, and on `cancelImport`; one left unfinished for a day
//! goes at the next start or import ([`drop_left_imports`]).
//!
//! Faithful details worth naming:
//! * `advance` reads the session **outside** its `try`, so a session file
//!   that doesn't parse is an uncaught throw (Next's empty 500), while
//!   anything the pipeline throws becomes `{state:"error", error, log}` —
//!   with `log` left out when the session has none.
//! * a bundle without `system` throws `Cannot read properties of undefined
//!   (reading 'userSettings')` and lands in that error state.
//! * merge strategy v1: deep-merge, import wins, arrays unioned by a
//!   sorted-key `JSON.stringify` identity (target's entries first).
//! * settings files are read with [`crate::settings`], so a malformed one
//!   errors and nothing is written over it.
//! * `decisions[meta.id]` where the id is `__proto__` is a JS setter, so
//!   the decision is never stored (the import re-pauses forever). Mirrored.
//! * every fs path built from the bundle (`importId`, a customization's
//!   `src/` file) is resolved and checked right above the call.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value, json};

use crate::settings::{self, Scope};
use crate::settings_check;
use crate::skills::Thrown;
use crate::updater::settings::SettingsPatch;
use crate::workspaces::CreateInputJs;
use crate::{asset_ingest, caps, customizations, customize_settings, js_string, keybindings};
use crate::{node_fs, node_path, now_ms, paths, safe_path, updater, workspaces};

use claudius_agent::js;

// ── paths ────────────────────────────────────────────────────────────────

/// `importsDir()` — `homedir()/.claude/.claudius/imports`.
pub fn imports_dir() -> String {
    node_path::join(&[&paths::claudius_root().to_string_lossy(), "imports"])
}

/// `sessionPath(importId)`, resolved and pinned inside [`imports_dir`].
/// `None` for an id that escapes it — the TS `path.join`s the URL's segment
/// and would read or write outside (a deliberate difference; the id is
/// generated server-side, so no real session reaches it).
fn session_path(import_id: &str) -> Option<String> {
    let base = imports_dir();
    let target = node_path::resolve(&[&base, &format!("{import_id}.json")]);
    target.starts_with(&format!("{base}/")).then_some(target)
}

/// `readSession`: the parsed file, `None` for ENOENT. A read error or a
/// file `JSON.parse` refuses is an `Err` — which every caller leaves
/// uncaught.
fn read_session(import_id: &str) -> Result<Option<Value>, Thrown> {
    let Some(path) = session_path(import_id) else {
        return Ok(None);
    };
    let bytes = match node_fs::sys::read_file(Path::new(&path)) {
        Ok(b) => b,
        Err(e) if e.code == "ENOENT" => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    js::json_parse(&String::from_utf8_lossy(&bytes))
        .map(Some)
        .map_err(|message| Thrown {
            name: "SyntaxError",
            message,
        })
}

/// `writeSession`: `mkdir -p`, a tmp file, then rename.
fn write_session(session: &Value) -> Result<(), Thrown> {
    let import_id = session
        .get("importId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let dir = imports_dir();
    node_fs::sys::mkdir_recursive(Path::new(&dir))?;
    let Some(file) = session_path(import_id) else {
        return Err(Thrown::path_injection("path escapes base directory"));
    };
    let tmp = format!("{file}.{}.{}.tmp", std::process::id(), now_ms());
    let mut body = js::stringify_pretty(session);
    body.push('\n');
    if !tmp.starts_with(&format!("{dir}/")) {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    // It holds whole settings files, so only its owner may read it (GF1114).
    let written = node_fs::write_bytes(&tmp, body.as_bytes(), 0o600)
        .and_then(|()| node_fs::rename(&tmp, &file));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        Thrown::error(e.message)
    })
}

/// How long an import that was left unfinished can still be gone on with.
const KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Deletes the files of imports nobody finished within [`KEPT_FOR`], and lets
/// only their owner read the rest. Best effort (GF1114).
pub fn drop_left_imports() {
    let dir = imports_dir();
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let target = node_path::resolve(&[&dir, &name]);
        if !target.starts_with(&format!("{dir}/")) || !name.starts_with("imp_") {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&target) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let age = meta.modified().ok().and_then(|m| m.elapsed().ok());
        if age.is_some_and(|age| age > KEPT_FOR) {
            let _ = std::fs::remove_file(&target);
        } else {
            let _ = node_fs::chmod(&target, 0o600);
        }
    }
}

/// `deleteSession` — best effort.
fn delete_session(import_id: &str) {
    if let Some(path) = session_path(import_id) {
        let _ = std::fs::remove_file(path);
    }
}

// ── JS value helpers ─────────────────────────────────────────────────────

/// JS `v.key`: a `TypeError` on `undefined` / `null`, else the own key
/// (`None` is `undefined`).
fn member<'a>(v: Option<&'a Value>, key: &str) -> Result<Option<&'a Value>, Thrown> {
    match v {
        None => Err(Thrown::type_error(format!(
            "Cannot read properties of undefined (reading '{key}')"
        ))),
        Some(Value::Null) => Err(Thrown::type_error(format!(
            "Cannot read properties of null (reading '{key}')"
        ))),
        Some(Value::Object(m)) => Ok(m.get(key)),
        Some(Value::Array(items)) => Ok(js::array_index(key).and_then(|i| items.get(i as usize))),
        Some(_) => Ok(None),
    }
}

/// JS `v?.key`.
fn opt<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    match v {
        Some(Value::Object(m)) => m.get(key),
        Some(Value::Array(items)) => js::array_index(key).and_then(|i| items.get(i as usize)),
        _ => None,
    }
}

/// `v?.kind === want`.
fn kind_is(v: Option<&Value>, want: &str) -> bool {
    opt(v, "kind").and_then(Value::as_str) == Some(want)
}

/// JS `v.length` for an array or string; `None` (`undefined`) otherwise.
fn js_length(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Array(items)) => Some(items.len() as f64),
        Some(Value::String(s)) => Some(js_string::len16(s) as f64),
        _ => None,
    }
}

/// JS `v.length` without optional chaining: a `TypeError` on `undefined` /
/// `null`, else [`js_length`].
fn length_of(v: Option<&Value>) -> Result<Option<f64>, Thrown> {
    member(v, "length")?;
    Ok(js_length(v))
}

/// `Object.keys(v).length`, which `null` refuses.
fn own_keys_len(v: Option<&Value>) -> usize {
    match v {
        Some(Value::Object(m)) => m.len(),
        Some(Value::Array(items)) => items.len(),
        Some(Value::String(s)) => js_string::len16(s),
        _ => 0,
    }
}

/// `String(v)` in a template literal.
fn text(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(v) => js_string::to_js_string(v).unwrap_or_else(|_| "[object Object]".into()),
    }
}

/// `a === b` where `None` is `undefined`; objects and arrays are never
/// equal to anything (reference identity).
fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Object(_) | Value::Array(_)), _) => false,
        (_, Some(Value::Object(_) | Value::Array(_))) => false,
        (Some(x), Some(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(p), Some(q)) => p == q,
            _ => x == y,
        },
        _ => false,
    }
}

/// `assertAbsoluteUserPath(input)` ([`safe_path`]); a non-string is
/// `typeof input !== "string"`'s "invalid path".
fn assert_absolute_user_path(input: Option<&Value>) -> Result<String, &'static str> {
    match input {
        Some(Value::String(s)) => safe_path::assert_absolute_user_path(s),
        _ => Err("invalid path"),
    }
}

// ── validation ───────────────────────────────────────────────────────────

/// `validateBundle(input)`: a known version and a workspaces array whose
/// entries each hold a `meta` with string `id` and `rootPath`.
pub fn validate_bundle(input: &Value) -> bool {
    if !matches!(input, Value::Object(_) | Value::Array(_)) {
        return false;
    }
    if opt(Some(input), "version").and_then(Value::as_f64) != Some(1.0) {
        return false;
    }
    let Some(list) = opt(Some(input), "workspaces").and_then(Value::as_array) else {
        return false;
    };
    for w in list {
        if !matches!(w, Value::Object(_) | Value::Array(_)) {
            return false;
        }
        let meta = opt(Some(w), "meta");
        if !meta.is_some_and(js::truthy) {
            return false;
        }
        if !opt(meta, "id").is_some_and(Value::is_string)
            || !opt(meta, "rootPath").is_some_and(Value::is_string)
        {
            return false;
        }
    }
    true
}

// ── deep merge ───────────────────────────────────────────────────────────

/// `mergeDeep(target, source)`: arrays unioned by [`stable_key`] (the
/// target's entries first), plain objects merged recursively, `null` or
/// `undefined` source keeping the target, anything else source-wins.
pub fn merge_deep(target: Option<&Value>, source: Option<&Value>) -> Option<Value> {
    if let (Some(Value::Array(t)), Some(Value::Array(s))) = (target, source) {
        let mut seen: Vec<String> = Vec::new();
        let mut out: Vec<Value> = Vec::new();
        for item in t.iter().chain(s.iter()) {
            let k = stable_key(Some(item));
            if !seen.contains(&k) {
                seen.push(k);
                out.push(item.clone());
            }
        }
        return Some(Value::Array(out));
    }
    if let (Some(Value::Object(t)), Some(Value::Object(s))) = (target, source) {
        let mut out = t.clone();
        for (k, v) in js::own_keys_order(s) {
            let merged = if out.contains_key(k) {
                merge_deep(out.get(k), Some(v))
            } else if k == "__proto__" {
                // `k in out` sees the inherited accessor, and the assignment
                // runs its setter: never an own key, so never printed.
                continue;
            } else if v.is_null() && OBJECT_PROTOTYPE_METHODS.contains(&k.as_str()) {
                // `k in out` sees the inherited method, and a `null` source
                // keeps it: a function-valued key `JSON.stringify` drops.
                continue;
            } else {
                Some(v.clone())
            };
            match merged {
                Some(m) => {
                    out.insert(k.clone(), m);
                }
                None => {
                    out.shift_remove(k);
                }
            }
        }
        return Some(Value::Object(out));
    }
    match source {
        None | Some(Value::Null) => target.cloned(),
        Some(v) => Some(v.clone()),
    }
}

/// A settings file merged with the backup's: [`merge_deep`], but
///
/// * each `mcpServers.<name>` is the backup's as a whole. The TS joins the two
///   lists of arguments and drops repeated ones, which leaves a server that
///   doesn't start (GF1028);
/// * a hook with a local one's matcher and command replaces it, where the TS
///   keeps both;
/// * a list keeps its own repeated items, so that restoring a backup on the
///   same machine changes nothing.
fn merge_settings(target: &Value, source: &Value) -> Value {
    let (Value::Object(t), Value::Object(s)) = (target, source) else {
        return merge_deep(Some(target), Some(source)).unwrap_or(Value::Null);
    };
    let mut rest = s.clone();
    let mut out = t.clone();
    if let (Some(Value::Object(mine)), Some(Value::Object(theirs))) =
        (out.get_mut("mcpServers"), s.get("mcpServers"))
    {
        for (name, server) in theirs.iter().filter(|(_, v)| !v.is_null()) {
            mine.insert(name.clone(), server.clone());
        }
        rest.shift_remove("mcpServers");
    }
    if let (Some(Value::Object(mine)), Some(Value::Object(theirs))) =
        (out.get_mut("hooks"), s.get("hooks"))
    {
        let mut other = theirs.clone();
        for (event, groups) in theirs {
            if let (Some(Value::Array(mine)), Value::Array(groups)) = (mine.get_mut(event), groups)
            {
                groups.iter().for_each(|g| merge_hook_group(mine, g));
                other.shift_remove(event);
            }
        }
        if other.is_empty() {
            rest.shift_remove("hooks");
        } else {
            rest.insert("hooks".into(), Value::Object(other));
        }
    }
    merge_lists(&Value::Object(out), &Value::Object(rest))
}

/// [`merge_deep`] with the target's lists kept as they are and only what they
/// lack added.
fn merge_lists(target: &Value, source: &Value) -> Value {
    match (target, source) {
        (Value::Array(t), Value::Array(s)) => {
            let mut seen: Vec<String> = t.iter().map(|v| stable_key(Some(v))).collect();
            let mut out = t.clone();
            for item in s {
                let k = stable_key(Some(item));
                if !seen.contains(&k) {
                    seen.push(k);
                    out.push(item.clone());
                }
            }
            Value::Array(out)
        }
        (Value::Object(t), Value::Object(s)) => {
            // What only the backup has goes through the TS's rules.
            let new: Map<String, Value> = s
                .iter()
                .filter(|(k, _)| !t.contains_key(*k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let mut out = t.clone();
            for (k, v) in out.iter_mut() {
                if let Some(theirs) = s.get(k) {
                    *v = merge_lists(v, theirs);
                }
            }
            merge_deep(Some(&Value::Object(out)), Some(&Value::Object(new))).unwrap_or(Value::Null)
        }
        _ => merge_deep(Some(target), Some(source)).unwrap_or(Value::Null),
    }
}

/// One of the backup's hook groups into the file's groups of that event.
fn merge_hook_group(groups: &mut Vec<Value>, group: &Value) {
    let matcher = |g: &Value| match g.get("matcher") {
        None | Some(Value::Null) => String::new(),
        m => text(m),
    };
    let known: Vec<String> = groups.iter().map(|g| stable_key(Some(g))).collect();
    if known.contains(&stable_key(Some(group))) {
        return;
    }
    let Some(Value::Array(hooks)) = group.get("hooks") else {
        groups.push(group.clone());
        return;
    };
    let command = |h: &Value| {
        let c = h.get("command").and_then(Value::as_str)?;
        Some((text(h.get("type")), c.to_owned()))
    };
    let mut missing = Vec::new();
    for hook in hooks {
        let mut there = groups
            .iter_mut()
            .filter(|g| matcher(g) == matcher(group))
            .filter_map(|g| g.get_mut("hooks").and_then(Value::as_array_mut))
            .flatten()
            .filter(|h| match command(hook) {
                Some(c) => command(h) == Some(c),
                None => stable_key(Some(h)) == stable_key(Some(hook)),
            })
            .peekable();
        if there.peek().is_none() {
            missing.push(hook.clone());
        }
        there.for_each(|h| *h = hook.clone());
    }
    if !missing.is_empty() || hooks.is_empty() {
        let mut group = group.clone();
        group["hooks"] = Value::Array(missing);
        groups.push(group);
    }
}

/// The methods every plain object inherits from `Object.prototype`, which
/// `k in out` finds without an own key.
const OBJECT_PROTOTYPE_METHODS: [&str; 11] = [
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// `stableKey(v)`: plain objects recursed with sorted keys, so key order
/// doesn't change an array entry's identity.
fn stable_key(v: Option<&Value>) -> String {
    match v {
        Some(Value::Array(items)) => {
            let parts: Vec<String> = items.iter().map(|i| stable_key(Some(i))).collect();
            format!("[{}]", parts.join(","))
        }
        Some(Value::Object(m)) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            let parts: Vec<String> = keys
                .iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        js_string::stringify(&Value::String((*k).clone())),
                        stable_key(m.get(*k))
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        // `JSON.stringify(v) ?? "null"` — `undefined` stringifies to nothing.
        None => "null".into(),
        Some(v) => js_string::stringify(v),
    }
}

// ── system merge ─────────────────────────────────────────────────────────

/// [`merge_settings`] into the file, without the backup's values that keep
/// Claude Code from reading it. Answers what was left out.
fn save_merged(scope: Scope, root: &str, backup: &Value) -> Result<Vec<String>, Thrown> {
    settings::with_settings_lock(scope, root, || {
        let (current, _) = settings::read_for_save(scope, root).map_err(thrown)?;
        let mut next = merge_settings(&current, backup);
        let mut left_out = Vec::new();
        if let Value::Object(next) = &mut next {
            let none = Map::new();
            let had = current.as_object().unwrap_or(&none);
            left_out = settings_check::leave_out(had, next);
        }
        settings::write_settings_value(scope, root, &next).map_err(thrown)?;
        Ok(left_out)
    })
}

/// `mergeSystem(bundle)`. Answers what its entries in the log say.
fn merge_system(bundle: Option<&Value>) -> Result<Vec<(&'static str, String)>, Thrown> {
    let mut notes = Vec::new();
    let sys = member(bundle, "system")?.cloned();
    let sys = sys.as_ref();

    if let Some(user) = member(sys, "userSettings")?.filter(|v| js::truthy(v)) {
        let left_out = save_merged(Scope::User, "", user)?;
        if !left_out.is_empty() {
            notes.push(("User settings", left_out_note(&left_out)));
        }
    }

    if let Some(c) = member(sys, "customizeSettings")?.filter(|v| js::truthy(v)) {
        // `setSettings({autoFixPrompt: c.autoFixPrompt})`: `{...current,
        // ...patch}`, where an `undefined` prompt is a key `JSON.stringify`
        // drops (so the file is written as `{}`).
        let mut next = customize_settings::get_settings().map_err(anyhow_thrown)?;
        match opt(Some(c), "autoFixPrompt") {
            Some(v) => {
                next.insert(customize_settings::AUTO_FIX_PROMPT.into(), v.clone());
            }
            None => {
                next.shift_remove(customize_settings::AUTO_FIX_PROMPT);
            }
        }
        customize_settings::write_settings(&next).map_err(anyhow_thrown)?;
    }

    if let Some(u) = member(sys, "updaterSettings")?.filter(|v| js::truthy(v)) {
        let mut patch = SettingsPatch::from_json(u);
        // Updates that were switched off here stay off.
        let now = updater::settings::get_updater_settings();
        let off = now.is_ok_and(|s| s.mode == "disabled");
        if off && patch.mode.take().is_some_and(|m| m != "disabled") {
            notes.push((
                "Updater",
                "updates stay switched off, as they were".to_owned(),
            ));
        }
        for (what, value) in [("remote", &mut patch.remote), ("branch", &mut patch.branch)] {
            if value
                .take_if(|v| !updater::settings::is_ref_name(v))
                .is_some()
            {
                notes.push((
                    "Updater",
                    format!("the {what} isn't a name and was left out"),
                ));
            }
        }
        updater::settings::patch_updater_settings(&patch).map_err(|e| Thrown::error(e.message))?;
    }

    if let Some(k) = member(sys, "keybindings")?.filter(|v| js::truthy(v)) {
        let home = paths::home_dir().to_string_lossy().into_owned();
        let current = keybindings::read_keybindings(&home)?;
        let next = merge_deep(current.get("data"), Some(k)).unwrap_or(Value::Null);
        keybindings::write_keybindings(&home, &next)?;
    }

    let list = member(bundle, "customizations")?.cloned();
    if list.as_ref().is_some_and(js::truthy) && js_length(list.as_ref()).is_some_and(|n| n > 0.0) {
        restore_customizations(list.as_ref(), true)?;
    }
    Ok(notes)
}

/// The backup's install-wide parts that [`merge_system`] writes, as JS's
/// `if (sys.…)` reads them.
fn system_part<'a>(bundle: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    opt(opt(bundle, "system"), key).filter(|v| js::truthy(v))
}

/// [`merge_system`] would write nothing (and not throw).
fn nothing_to_merge(bundle: Option<&Value>) -> bool {
    let keys = [
        "userSettings",
        "customizeSettings",
        "updaterSettings",
        "keybindings",
    ];
    opt(bundle, "system").is_some_and(Value::is_object)
        && keys.iter().all(|k| system_part(bundle, k).is_none())
        && match opt(bundle, "customizations") {
            None => true,
            Some(Value::Array(list)) => list.is_empty(),
            Some(_) => false,
        }
}

/// What [`merge_system`] throws for the files here and the backup as they
/// are, before anybody is asked anything.
fn check_system(bundle: Option<&Value>) -> Result<(), Thrown> {
    member(member(bundle, "system")?, "userSettings")?;
    if system_part(bundle, "userSettings").is_some() {
        settings::read_for_save(Scope::User, "").map_err(thrown)?;
    }
    if system_part(bundle, "customizeSettings").is_some() {
        customize_settings::get_settings().map_err(anyhow_thrown)?;
    }
    if system_part(bundle, "keybindings").is_some() {
        keybindings::read_keybindings(&paths::home_dir().to_string_lossy())?;
    }
    let list = opt(bundle, "customizations");
    if list.is_some_and(js::truthy) && js_length(list).is_some_and(|n| n > 0.0) {
        restore_customizations(list, false)?;
    }
    Ok(())
}

/// "left out: verbose must be true or false".
fn left_out_note(left_out: &[String]) -> String {
    format!("left out: {}", left_out.join("; "))
}

/// The backup's `defaults` for a workspace, with limits that count: a cap in
/// text as its number, and one that isn't an amount left out, as is an
/// allow-list that isn't one. Answers what was left out.
fn checked_defaults(defaults: Option<&Value>) -> (Option<Value>, Vec<String>) {
    let Some(Value::Object(backup)) = defaults else {
        return (defaults.cloned(), Vec::new());
    };
    let mut out = backup.clone();
    for (key, ..) in caps::WORKSPACE_CAPS {
        if let Some(v @ Value::String(_)) = backup.get(key)
            && let Ok(Some(n)) = caps::stored(Some(v))
        {
            out.insert(key.into(), crate::js_num(n));
        }
    }
    let found = caps::defaults_problems(None, Some(&Value::Object(out.clone())));
    let left_out = found
        .into_iter()
        .map(|(key, why)| {
            out.shift_remove(key);
            why
        })
        .collect();
    (Some(Value::Object(out)), left_out)
}

fn thrown(e: settings::SettingsError) -> Thrown {
    Thrown {
        name: e.name(),
        message: e.to_string(),
    }
}

/// An `anyhow` error (its message is the one Node or V8 gives) as the
/// `Error` the TS throws.
fn anyhow_thrown(e: anyhow::Error) -> Thrown {
    Thrown {
        name: "Error",
        message: e.to_string(),
    }
}

/// `/^cust_[a-f0-9]{12}$/`.
fn valid_cust_id(id: &str) -> bool {
    id.len() == 17
        && id.starts_with("cust_")
        && id[5..]
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `restoreCustomizations(customizations)`. The TS runs these through
/// `Promise.all`, whose interleaved `index.json` read-modify-writes lose
/// all but one record; here they run in order, so each lands.
///
/// Without `write`, only what would throw before anything is written.
fn restore_customizations(list: Option<&Value>, write: bool) -> Result<(), Thrown> {
    let Some(Value::Array(items)) = list else {
        return Err(Thrown::type_error("customizations.map is not a function"));
    };
    let store = customizations::Store::from_env();
    for bundled in items {
        // `const { meta, publishedFiles } = bundled`.
        if bundled.is_null() {
            return Err(Thrown::type_error(
                "Cannot destructure property 'meta' of 'bundled' as it is null.",
            ));
        }
        let meta = opt(Some(bundled), "meta").cloned();
        let published = opt(Some(bundled), "publishedFiles").cloned();

        let id = member(meta.as_ref(), "id")?.cloned();
        if !valid_cust_id(&text(id.as_ref())) {
            let shown = match &id {
                None => "undefined".to_owned(),
                Some(v) => js_string::stringify(v),
            };
            return Err(Thrown::path_injection(&format!(
                "invalid customization id: {shown}"
            )));
        }
        let id = id.as_ref().and_then(Value::as_str).unwrap_or_default();

        if write {
            store
                .upsert_customization_record(meta.as_ref().unwrap_or(&Value::Null))
                .map_err(|e| Thrown::error(e.to_string()))?;
        }

        let src_dir = store.customization_src_dir(id);
        let Some(Value::Array(files)) = published.as_ref() else {
            return Err(Thrown::type_error(match published {
                None => "Cannot read properties of undefined (reading 'map')".to_owned(),
                Some(Value::Null) => "Cannot read properties of null (reading 'map')".to_owned(),
                Some(_) => "publishedFiles.map is not a function".to_owned(),
            }));
        };
        for f in files {
            // `async ({ path, content }) => …`: destructuring `null` rejects
            // (any other primitive just has no such keys).
            if f.is_null() {
                return Err(Thrown::type_error(
                    "Cannot destructure property 'path' of 'object null' as it is null.",
                ));
            }
            let content = opt(Some(f), "content");
            // `join(srcDir, path)` validates its arguments.
            let Some(Value::String(rel)) = opt(Some(f), "path") else {
                return Err(Thrown::type_error(format!(
                    "The \"path\" argument must be of type string. Received {}",
                    received(opt(Some(f), "path"))
                )));
            };
            let joined = node_path::join(&[&src_dir, rel]);
            let target =
                safe_path::assert_within(&src_dir, &joined).map_err(Thrown::path_injection)?;
            if write {
                node_fs::sys::mkdir_recursive(Path::new(&node_path::dirname(&target)))?;
            }
            // `writeFile(target, content, "utf-8")` takes a string or any
            // iterable (an array: each chunk through `Buffer.from`); the
            // rest is refused before the file is opened.
            let chunks: Vec<&Value> = match content {
                Some(c @ Value::String(_)) => vec![c],
                Some(Value::Array(items)) => items.iter().collect(),
                other => {
                    return Err(Thrown::type_error(format!(
                        "The \"data\" argument must be of type string or an instance of Buffer, TypedArray, or DataView. Received {}",
                        received(other)
                    )));
                }
            };
            let sink = node_path::resolve(&[&target]);
            if sink == src_dir {
                // A path that is `srcDir` itself (`""`, `"."`): `src/` is
                // a directory, so the open is EISDIR, as in the TS. A
                // missing `src/` the TS would create as a file; refused.
                if std::fs::metadata(&src_dir).is_ok_and(|m| m.is_dir()) {
                    #[cfg(unix)]
                    let err = node_fs::uv_exception(
                        &std::io::Error::from_raw_os_error(libc::EISDIR),
                        "open",
                        Some(Path::new(&sink)),
                        None,
                    );
                    // No errno off unix (U21c2w2c: this didn't compile on
                    // Windows); libuv's own EISDIR there, `UV__EISDIR`.
                    #[cfg(not(unix))]
                    let err = node_fs::NodeError {
                        code: "EISDIR".to_owned(),
                        errno: -4068,
                        syscall: "open",
                        path: Some(sink.clone()),
                        dest: None,
                        message: format!("EISDIR: illegal operation on a directory, open '{sink}'"),
                    };
                    return Err(err.into());
                }
                return Err(Thrown::path_injection("path escapes base directory"));
            }
            if !write {
                for chunk in &chunks {
                    buffer_from(chunk)?;
                }
                continue;
            }
            // Resolved against `src_dir` and checked right above the write.
            if !sink.starts_with(&format!("{src_dir}/")) {
                return Err(Thrown::path_injection("path escapes base directory"));
            }
            write_chunks(Path::new(&sink), &chunks)?;
        }
    }
    Ok(())
}

/// `fs.promises.writeFile(path, data)` for a string (one chunk) or an
/// array: the file is opened (created or truncated) first, then each chunk
/// is written in turn, so a chunk `Buffer.from` refuses leaves the ones
/// before it on disk.
fn write_chunks(path: &Path, chunks: &[&Value]) -> Result<(), Thrown> {
    use std::io::Write as _;
    let mut file = std::fs::File::create(path)
        .map_err(|e| node_fs::uv_exception(&e, "open", Some(path), None))?;
    for chunk in chunks {
        let bytes = buffer_from(chunk)?;
        file.write_all(&bytes)
            .map_err(|e| node_fs::uv_exception(&e, "write", None, None))?;
    }
    Ok(())
}

/// `Buffer.from(chunk, "utf8")`: a string's UTF-8, an array's elements as
/// bytes (`ToNumber`, then modulo 256). Anything else throws. (An object
/// with a `length`, or `{type: "Buffer", data}`, which Node also turns into
/// bytes, is refused here too.)
fn buffer_from(chunk: &Value) -> Result<Vec<u8>, Thrown> {
    match chunk {
        Value::String(s) => Ok(js_string::lossy(s).as_bytes().to_vec()),
        Value::Array(items) => Ok(items.iter().map(to_uint8).collect()),
        other => Err(Thrown::type_error(format!(
            "The first argument must be of type string or an instance of Buffer, ArrayBuffer, or Array or an Array-like Object. Received {}",
            received(Some(other))
        ))),
    }
}

/// `ToUint8(v)`, the byte a typed-array store keeps.
fn to_uint8(v: &Value) -> u8 {
    let n = match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        Value::String(s) => js::to_number(s),
        // `ToPrimitive` of an array is its `join(",")`; a plain object is
        // `"[object Object]"`.
        Value::Array(_) => js::to_number(&js::to_string(Some(v))),
        Value::Object(_) => f64::NAN,
    };
    if !n.is_finite() {
        return 0;
    }
    n.trunc().rem_euclid(256.0) as u8
}

/// Node's `determineSpecificType`: the tail of an `ERR_INVALID_ARG_TYPE`
/// message.
fn received(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => format!("type boolean ({b})"),
        Some(Value::Number(n)) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            if x == 0.0 && x.is_sign_negative() {
                "type number (-0)".into()
            } else {
                format!("type number ({})", js::number_to_string(x))
            }
        }
        Some(Value::Array(_)) => "an instance of Array".into(),
        Some(Value::Object(_)) => "an instance of Object".into(),
        Some(Value::String(s)) => {
            let shown = if js_string::len16(s) > 28 {
                let head: Vec<u16> = s.encode_utf16().take(25).collect();
                format!("{}...", String::from_utf16_lossy(&head))
            } else {
                s.clone()
            };
            if shown.contains('\'') {
                format!("type string ({})", js_string::stringify(&json!(shown)))
            } else {
                format!("type string ('{shown}')")
            }
        }
    }
}

// ── hazards and commit ───────────────────────────────────────────────────

#[derive(Clone, Debug)]
enum Hazard {
    MissingRoot,
    NotADirectory(String),
    IdCollision(Value),
    PathCollision(Value),
    /// The folder can't be used here, or can't be asked; why (GF1040).
    BadRoot(String),
    /// One of its settings files can't be read or written; which, and why.
    BadSettings(String),
}

/// Why the backup's settings for `scope` couldn't be merged into `root`.
fn settings_problem(scope: Scope, root: &str) -> Option<String> {
    let file = settings::path_for(scope, root).display().to_string();
    if let Err(e) = settings::read_for_save(scope, root) {
        return Some(match e {
            settings::SettingsError::Parse { .. } => e.to_string(),
            e => format!("{file} can't be read: {e}"),
        });
    }
    // The save makes a temporary file next to it, or first the folder.
    let base = node_path::resolve(&[root]);
    let dir = node_path::dirname(&file);
    let dir = if dir.starts_with(&format!("{base}/")) && std::fs::metadata(&dir).is_ok() {
        dir
    } else {
        base
    };
    let e = node_fs::access(&dir, node_fs::W_OK).err()?;
    Some(format!("{file} can't be written: {}", e.message))
}

/// The first of the workspace's settings files that couldn't take the
/// backup's. A folder that isn't there has none.
fn bad_settings(ws: Option<&Value>, root: &str) -> Result<Option<Hazard>, Thrown> {
    if !std::fs::metadata(root).is_ok_and(|m| m.is_dir()) {
        return Ok(None);
    }
    Ok(bundled_settings(ws)?
        .iter()
        .find_map(|(scope, _)| settings_problem(*scope, root))
        .map(Hazard::BadSettings))
}

/// A workspace's settings in the backup, of the scopes that have any.
fn bundled_settings(ws: Option<&Value>) -> Result<Vec<(Scope, Value)>, Thrown> {
    let mut out = Vec::new();
    for (key, scope) in [
        ("projectSettings", Scope::Project),
        ("localSettings", Scope::Local),
    ] {
        let incoming = member(ws, key)?.cloned();
        if let Some(v) = incoming.filter(|v| js::truthy(v) && own_keys_len(Some(v)) > 0) {
            out.push((scope, v));
        }
    }
    Ok(out)
}

/// `detectHazard(incoming, resolvedRootPath, existing)`: collisions first
/// (cheap, and a heal answer may point at a colliding workspace), then the
/// `stat`.
fn detect_hazard(
    incoming: Option<&Value>,
    resolved_root_path: &str,
    existing: &[Value],
) -> Result<Option<Hazard>, Thrown> {
    let incoming_id = member(incoming, "id")?.cloned();
    for w in existing {
        if strict_eq(member(Some(w), "id")?, incoming_id.as_ref()) {
            return Ok(Some(Hazard::IdCollision(w.clone())));
        }
    }
    let root = Value::String(resolved_root_path.to_owned());
    for w in existing {
        if strict_eq(member(Some(w), "rootPath")?, Some(&root)) {
            return Ok(Some(Hazard::PathCollision(w.clone())));
        }
    }
    match std::fs::metadata(resolved_root_path) {
        Ok(m) if !m.is_dir() => Ok(Some(Hazard::NotADirectory(resolved_root_path.to_owned()))),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Some(Hazard::MissingRoot)),
        Err(e) => {
            let e = node_fs::uv_exception(&e, "stat", Some(Path::new(resolved_root_path)), None);
            Ok(Some(Hazard::BadRoot(e.message)))
        }
    }
}

/// `shapePause(hazard, wsIndex, workspace)`. The two that end the TS's import
/// (GF1040) are asked as the questions both dialogs know, with "Pick new
/// folder" and "Skip". Neither dialog has a place for the reason, so it goes
/// with the name.
fn shape_pause(hazard: &Hazard, ws_index: f64, workspace: &Value) -> Value {
    let i = crate::js_num(ws_index);
    let named = |why: &str| {
        let mut ws = workspace.clone();
        ws["name"] = json!(format!("{} ({why})", text(ws.get("name"))));
        ws
    };
    match hazard {
        Hazard::BadRoot(why) | Hazard::BadSettings(why) => {
            json!({ "kind": "missing_root", "wsIndex": i, "workspace": named(why) })
        }
        Hazard::MissingRoot => {
            json!({ "kind": "missing_root", "wsIndex": i, "workspace": workspace })
        }
        Hazard::NotADirectory(root) => json!({
            "kind": "not_a_directory", "wsIndex": i, "workspace": workspace, "rootPath": root,
        }),
        Hazard::IdCollision(existing) => json!({
            "kind": "id_collision", "wsIndex": i, "incoming": workspace, "existing": existing,
        }),
        Hazard::PathCollision(existing) => json!({
            "kind": "path_collision", "wsIndex": i, "incoming": workspace, "existing": existing,
        }),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Collision {
    Create,
    Update,
    Rename,
}

/// The defaults that limit what Claude may do in a workspace.
const PROTECTIONS: [&str; 7] = [
    "restrictedMode",
    "sandboxEnabled",
    "sandboxNetworkStrictAllowlist",
    "sandboxDisallowUnsandboxedCommands",
    "maxBudgetUsd",
    "taskBudgetTokens",
    "maxTurns",
];

/// The workspace's `here` defaults with the backup's over them, key by key.
fn over_defaults(here: Option<&Value>, backup: Option<&Value>) -> Option<Value> {
    match (here, backup) {
        (Some(Value::Object(here)), Some(Value::Object(backup))) => {
            let mut all = here.clone();
            // A protection that is on here isn't taken off without asking.
            let kept = |k: &str, v: &Value| {
                PROTECTIONS.contains(&k) && !js::truthy(v) && here.get(k).is_some_and(js::truthy)
            };
            let new = backup.iter().filter(|(k, v)| !kept(k, v));
            all.extend(new.map(|(k, v)| (k.clone(), v.clone())));
            Some(Value::Object(all))
        }
        (_, backup) => backup.cloned(),
    }
}

/// `commitWorkspace(ws, rootPath, collision, renameTo)`: create or update
/// the workspace, restore its icon (best effort), then write the bundle's
/// project / local settings into the now-known-good rootPath. `shown` is the
/// workspace the question named, which is the one updated.
fn commit_workspace(
    ws: Option<&Value>,
    root_path: &str,
    collision: Collision,
    shown: Option<&Value>,
    rename_to: Option<&Value>,
) -> Result<Map<String, Value>, Thrown> {
    let meta = member(ws, "meta")?.cloned();
    let meta = meta.as_ref();
    // `renameTo ?? meta.name`.
    let name = match rename_to.filter(|v| !v.is_null()) {
        Some(v) => Some(v.clone()),
        None => member(meta, "name")?.cloned(),
    };
    let carry: Vec<(&str, Option<Value>)> = vec![
        ("commitPrefix", member(meta, "commitPrefix")?.cloned()),
        ("kind", member(meta, "kind")?.cloned()),
        ("navOrder", member(meta, "navOrder")?.cloned()),
    ];
    let icon = member(meta, "icon")?.cloned();
    let (defaults, left_out) = checked_defaults(member(meta, "defaults")?);
    let mut notes: Vec<String> = Vec::new();
    if !left_out.is_empty() {
        notes.push(left_out_note(&left_out));
    }
    // A backup without a mode is of a workspace that asks.
    let set = match &defaults {
        None | Some(Value::Null) => Some(Map::new()),
        Some(d) => d.as_object().cloned(),
    };
    let asking = set.and_then(|mut d| {
        let none = d.get("permissionMode").is_none_or(Value::is_null);
        none.then(|| {
            d.insert("permissionMode".into(), json!("default"));
            Value::Object(d)
        })
    });
    let root_value = Value::String(root_path.to_owned());

    let create = |name: Option<&Value>| -> Result<Value, Thrown> {
        workspaces::create_raw_js(CreateInputJs {
            name,
            root_path: Some(&root_value),
            icon: icon.as_ref(),
            defaults: asking.as_ref().or(defaults.as_ref()),
        })
        .map_err(|e| Thrown::error(e.to_string()))?
        .map_err(Thrown::type_error)
    };

    let mut stayed = false;
    let (id, action): (String, &str) = if collision == Collision::Update {
        let existing = workspaces::list_raw().map_err(|e| Thrown::error(e.to_string()))?;
        // Not the first with the backup's id or folder, which may be another
        // workspace than the question's (GF791).
        let shown_id = member(shown, "id")?;
        let mut found: Option<Value> = None;
        for w in &existing {
            if strict_eq(member(Some(w), "id")?, shown_id) {
                found = Some(w.clone());
                break;
            }
        }
        match found {
            // The row vanished between detection and commit: create new.
            None => {
                let created = create(name.as_ref())?;
                (text(created.get("id")), "created")
            }
            Some(w) => {
                let id = text(w.get("id"));
                stayed = w.get("rootPath") == Some(&root_value);
                let mut patch: Vec<(&str, Option<Value>)> = vec![
                    ("name", name.clone()),
                    ("rootPath", Some(root_value.clone())),
                    ("icon", icon.clone()),
                    (
                        "defaults",
                        over_defaults(w.get("defaults"), defaults.as_ref()),
                    ),
                ];
                patch.extend(carry.iter().cloned());
                // What the backup doesn't have stays; the TS removes it (GF1041).
                patch.retain(|(_, v)| v.as_ref().is_some_and(|v| !v.is_null()));
                workspaces::update_raw_js(&id, &patch).map_err(|e| Thrown::error(e.to_string()))?;
                (id, "updated")
            }
        }
    } else {
        let created = create(name.as_ref())?;
        let id = text(created.get("id"));
        let action = if collision == Collision::Rename {
            "renamed"
        } else {
            "created"
        };
        // `Object.values(carryOver).some((v) => v !== undefined)`.
        if carry.iter().any(|(_, v)| v.is_some()) {
            workspaces::update_raw_js(&id, &carry).map_err(|e| Thrown::error(e.to_string()))?;
        }
        (id, action)
    };

    // Icon bytes under the *new* id — best effort, as the TS catch is silent.
    if let Some(bytes) = member(ws, "iconBytes")?.filter(|v| js::truthy(v)) {
        let ext = text(opt(Some(bytes), "ext"));
        if let Some(Value::String(b64)) = opt(Some(bytes), "base64") {
            let _ = workspaces::write_icon(&id, &ext, &asset_ingest::buffer_from_base64(b64));
        }
    }

    for (scope, incoming) in bundled_settings(ws)? {
        let left_out = save_merged(scope, root_path, &incoming)?;
        if !left_out.is_empty() {
            let file = settings::path_for(scope, "").display().to_string();
            let name = file.rsplit('/').next().unwrap_or_default();
            notes.push(format!("{name}: {}", left_out_note(&left_out)));
        }
    }

    let mut entry = Map::new();
    entry.insert("wsIndex".into(), json!(-1));
    entry.insert("workspaceId".into(), json!(id));
    entry.insert("action".into(), json!(action));
    // `rootPath !== meta.rootPath` — the healed path is recorded.
    if !strict_eq(Some(&root_value), member(meta, "rootPath")?) {
        let what = if stayed {
            "kept its folder"
        } else {
            "rootPath rewritten to"
        };
        notes.insert(0, format!("{what} {root_path}"));
    }
    if !notes.is_empty() {
        entry.insert("note".into(), json!(notes.join("; ")));
    }
    Ok(entry)
}

// ── public API ───────────────────────────────────────────────────────────

/// One step at a time: the same answer sent twice must not run the step for
/// its workspace twice (GF791).
static STEP: Mutex<()> = Mutex::new(());

/// `startImport(bundle)`: a fresh session, written, then advanced.
pub fn start_import(bundle: &Value) -> Result<Value, Thrown> {
    let import_id = format!("imp_{}", &uuid::Uuid::new_v4().simple().to_string()[..16]);
    let mut session = Map::new();
    session.insert("importId".into(), json!(import_id));
    session.insert("createdAt".into(), json!(now_ms()));
    session.insert("bundle".into(), bundle.clone());
    session.insert("mergeStrategy".into(), json!("merge"));
    session.insert("cursor".into(), json!(0));
    session.insert("systemDone".into(), json!(false));
    session.insert("decisions".into(), json!({}));
    session.insert("log".into(), json!([]));
    let _step = STEP.lock().unwrap_or_else(PoisonError::into_inner);
    drop_left_imports();
    write_session(&Value::Object(session))?;
    advance(&import_id)
}

/// `getImportProgress(importId)`: `None` when there is no session file.
/// Side-effecting by design — it runs the worker, which is idempotent up to
/// the next hazard.
pub fn get_import_progress(import_id: &str) -> Result<Option<Value>, Thrown> {
    let _step = STEP.lock().unwrap_or_else(PoisonError::into_inner);
    // `if (!session) return null`: a missing file, or one holding `null` /
    // `0` / `""` / `false`.
    let Some(session) = read_session(import_id)?.filter(js::truthy) else {
        return Ok(None);
    };
    // `session.cursor >= session.bundle.workspaces.length` — the property
    // reads throw (uncaught by the route) when `bundle` or `workspaces` is
    // missing.
    let list = member(member(Some(&session), "bundle")?, "workspaces")?.cloned();
    let total = length_of(list.as_ref())?;
    let cursor = opt(Some(&session), "cursor").and_then(Value::as_f64);
    let done = matches!((cursor, total), (Some(c), Some(t)) if c >= t)
        && opt(Some(&session), "systemDone").is_some_and(js::truthy);
    if done {
        return Ok(Some(progress_done(
            import_id,
            cursor,
            total,
            opt(Some(&session), "log").cloned(),
        )));
    }
    advance(import_id).map(Some)
}

/// `cancelImport(importId)`. Not while a step runs, which would write the
/// file again.
pub fn cancel_import(import_id: &str) {
    let _step = STEP.lock().unwrap_or_else(PoisonError::into_inner);
    delete_session(import_id);
}

/// `resolve(importId, {wsIndex, decision})`: validate the decision, record
/// it on the session, then advance.
pub fn resolve(import_id: &str, ws_index: f64, decision: &Value) -> Result<Value, Thrown> {
    let _step = STEP.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(session) = read_session(import_id)?.filter(js::truthy) else {
        return Ok(error_progress(
            import_id,
            "import session not found",
            Some(json!([])),
        ));
    };
    let mut session = session;
    let log = opt(Some(&session), "log").cloned();
    let ws = index_of(
        member(member(Some(&session), "bundle")?, "workspaces")?,
        ws_index,
    );
    let Some(ws) = ws.filter(|v| js::truthy(v)).cloned() else {
        return Ok(error_progress(
            import_id,
            &format!("invalid wsIndex {}", js::number_to_string(ws_index)),
            log,
        ));
    };
    // A repeated answer to a question that is done: the one that is open now
    // comes back, and its own answer isn't touched (GF791).
    let open = match open_question(&session) {
        Ok(Some(open)) => Some(open.ws_index),
        _ => opt(Some(&session), "cursor").and_then(Value::as_f64),
    };
    if open.is_some_and(|open| ws_index < open) {
        return advance(import_id);
    }
    if kind_is(Some(decision), "heal")
        && let Err(message) = assert_absolute_user_path(opt(Some(decision), "newRootPath"))
    {
        return Ok(error_progress(import_id, message, log));
    }
    if kind_is(Some(decision), "rename") {
        // `input.decision.newName.trim()` throws on a missing newName.
        let Some(Value::String(new_name)) = opt(Some(decision), "newName") else {
            return Err(Thrown::type_error(format!(
                "Cannot read properties of {} (reading 'trim')",
                if matches!(opt(Some(decision), "newName"), Some(Value::Null)) {
                    "null"
                } else {
                    "undefined"
                }
            )));
        };
        if js::trim(new_name).is_empty() {
            return Ok(error_progress(import_id, "newName required", log));
        }
    }
    // `session.decisions[ws.meta.id] = input.decision`: the reads throw on a
    // missing `meta`, and so does the write on a missing `decisions`.
    let id = text(member(member(Some(&ws), "meta")?, "id")?);
    let of = match opt(Some(&session), "decisions") {
        None => Some("undefined"),
        Some(Value::Null) => Some("null"),
        Some(_) => None,
    };
    if let Some(of) = of {
        return Err(Thrown::type_error(format!(
            "Cannot set properties of {of} (setting '{id}')"
        )));
    }
    if let Some(decisions) = session
        .as_object_mut()
        .and_then(|m| m.get_mut("decisions"))
        .and_then(Value::as_object_mut)
        // `decisions["__proto__"] = …` runs the prototype setter, so the
        // decision is never stored. Mirrored.
        .filter(|_| id != "__proto__")
    {
        let mut decision = decision.clone();
        // "Overwrite" or "Rename" after "Pick new folder" is about that
        // folder; the TS goes back to the backup's.
        if let Some(picked) = decisions.get(&id).and_then(|d| d.get("newRootPath"))
            && let Value::Object(m) = &mut decision
            && matches!(
                m.get("kind").and_then(Value::as_str),
                Some("overwrite" | "rename")
            )
        {
            m.insert("newRootPath".into(), picked.clone());
        }
        decisions.insert(id, decision);
    }
    write_session(&session)?;
    advance(import_id)
}

/// `{state: "done", importId, processed, total, log}`, each `undefined`
/// field left out as `JSON.stringify` drops it.
fn progress_done(
    import_id: &str,
    processed: Option<f64>,
    total: Option<f64>,
    log: Option<Value>,
) -> Value {
    let mut m = Map::new();
    m.insert("state".into(), json!("done"));
    m.insert("importId".into(), json!(import_id));
    if let Some(p) = processed {
        m.insert("processed".into(), crate::js_num(p));
    }
    if let Some(t) = total {
        m.insert("total".into(), crate::js_num(t));
    }
    if let Some(log) = log {
        m.insert("log".into(), log);
    }
    Value::Object(m)
}

/// `{state: "error", importId, error, log}`; a session without a `log`
/// leaves the key out, as `JSON.stringify` drops `undefined`.
fn error_progress(import_id: &str, error: &str, log: Option<Value>) -> Value {
    let mut m = Map::new();
    m.insert("state".into(), json!("error"));
    m.insert("importId".into(), json!(import_id));
    m.insert("error".into(), json!(error));
    if let Some(log) = log {
        m.insert("log".into(), log);
    }
    Value::Object(m)
}

/// `arr[i]` for a numeric index (`ToPropertyKey` of a non-integer finds no
/// element).
fn index_of(v: Option<&Value>, i: f64) -> Option<&Value> {
    let items = v?.as_array()?;
    if i < 0.0 || i.fract() != 0.0 || !i.is_finite() {
        return None;
    }
    items.get(i as usize)
}

/// The worker loop — `advance(importId)`.
fn advance(import_id: &str) -> Result<Value, Thrown> {
    // Outside the `try`: a session file that doesn't parse throws.
    let Some(session) = read_session(import_id)?.filter(js::truthy) else {
        return Ok(error_progress(
            import_id,
            "import session not found",
            Some(json!([])),
        ));
    };
    let mut session = session;
    match run(&mut session, import_id) {
        Ok(progress) => Ok(progress),
        Err(e) => Ok(error_progress(
            import_id,
            &e.message,
            opt(Some(&session), "log").cloned(),
        )),
    }
}

/// What the import does with one workspace of the backup.
enum Step {
    Skip,
    Ask(Hazard),
    Write {
        root_path: String,
        collision: Collision,
        /// The workspace the question named.
        shown: Option<Value>,
        new_name: Option<Value>,
    },
}

/// The next step for `ws`, answered with `decision`, where the workspaces
/// here are `existing`.
fn next_step(
    ws: Option<&Value>,
    decision: Option<&Value>,
    existing: &[Value],
) -> Result<Step, Thrown> {
    if kind_is(decision, "skip") {
        return Ok(Step::Skip);
    }
    let meta = member(ws, "meta")?;
    // The folder picked before a question about the same id still counts.
    let requested = match opt(decision, "newRootPath") {
        Some(p) => Some(p.clone()),
        None => member(meta, "rootPath")?.cloned(),
    };
    let (root_path, hazard) = match assert_absolute_user_path(requested.as_ref()) {
        Ok(p) => {
            let hazard = detect_hazard(meta, &p, existing)?;
            (p, hazard)
        }
        Err(why) => (String::new(), Some(Hazard::BadRoot(why.to_owned()))),
    };
    let overwrite = kind_is(decision, "overwrite");
    let rename = kind_is(decision, "rename");
    let shown = match &hazard {
        Some(Hazard::IdCollision(w) | Hazard::PathCollision(w)) => Some(w.clone()),
        _ => None,
    };
    let collides = shown.is_some();
    // "Overwrite local" updates the workspace here where it is: the
    // backup's settings go into its own folder, unless another one was
    // picked (GF698; the TS moves it to the backup's).
    let own = (shown.as_ref())
        .filter(|_| overwrite && opt(decision, "newRootPath").is_none())
        .and_then(|w| w.get("rootPath")?.as_str().map(str::to_owned));
    let gone = own.as_ref().is_some_and(|p| !Path::new(p).is_dir());
    let root_path = own.unwrap_or(root_path);
    // Before anything of this workspace is written (GF1040).
    let hazard = match hazard {
        None => bad_settings(ws, &root_path)?,
        Some(_) if gone => Some(Hazard::BadRoot(format!("its folder {root_path} is gone"))),
        Some(_) if collides && (overwrite || rename) => bad_settings(ws, &root_path)?.or(hazard),
        hazard => hazard,
    };
    let (collision, shown, new_name) = match hazard {
        None => (Collision::Create, None, None),
        // Its earlier answer doesn't fit this question: ask.
        Some(h @ (Hazard::BadRoot(_) | Hazard::BadSettings(_))) => return Ok(Step::Ask(h)),
        Some(_) if overwrite => (Collision::Update, shown, None),
        Some(_) if rename => (Collision::Rename, None, opt(decision, "newName").cloned()),
        Some(h) => return Ok(Step::Ask(h)),
    };
    Ok(Step::Write {
        root_path,
        collision,
        shown,
        new_name,
    })
}

/// The backup's workspace at `i`, and the answer given for it.
fn entry_at(session: &Value, i: f64) -> Result<(Option<&Value>, Option<&Value>), Thrown> {
    let list = member(opt(Some(session), "bundle"), "workspaces")?;
    let ws = index_of(list, i);
    let meta_id = member(member(ws, "meta")?, "id")?;
    let decision = member(opt(Some(session), "decisions"), &text(meta_id))?;
    Ok((ws, decision))
}

/// A question nobody answered yet.
struct Question {
    hazard: Hazard,
    ws_index: f64,
}

/// The first open question of all that is left to import, as if what comes
/// before it were done. Writes nothing.
fn open_question(session: &Value) -> Result<Option<Question>, Thrown> {
    let list = member(opt(Some(session), "bundle"), "workspaces")?;
    let total = length_of(list)?.unwrap_or(0.0);
    let cursor = opt(Some(session), "cursor").and_then(Value::as_f64);
    let mut ws_index = cursor.unwrap_or(f64::NAN);
    let mut existing = workspaces::list_raw().map_err(|e| Thrown::error(e.to_string()))?;
    while ws_index < total {
        let (ws, decision) = entry_at(session, ws_index)?;
        match next_step(ws, decision, &existing)? {
            Step::Skip => {}
            Step::Ask(hazard) => return Ok(Some(Question { hazard, ws_index })),
            Step::Write {
                root_path,
                collision,
                shown,
                new_name,
            } => {
                let name = match new_name.filter(|v| !v.is_null()) {
                    Some(name) => name,
                    None => json!(text(member(member(ws, "meta")?, "name")?)),
                };
                let id = shown.as_ref().and_then(|w| w.get("id"));
                let here = (existing.iter_mut())
                    .find(|w| collision == Collision::Update && id.is_some() && w.get("id") == id);
                match here {
                    Some(here) => {
                        here["name"] = name;
                        here["rootPath"] = json!(root_path);
                    }
                    // It gets its id once it is made.
                    None => existing.push(json!({
                        "id": format!("new-{}", js::number_to_string(ws_index)),
                        "icon": workspaces::default_letter_icon(name.as_str().unwrap_or(""), ""),
                        "name": name,
                        "rootPath": root_path,
                    })),
                }
            }
        }
        ws_index += 1.0;
    }
    Ok(None)
}

/// `{state: "paused", …}` for `open`. `nothingWritten` isn't the TS's: a
/// cancel leaves everything as it was.
fn paused(session: &Value, import_id: &str, open: &Question) -> Result<Value, Thrown> {
    let bundle = opt(Some(session), "bundle");
    let log = opt(Some(session), "log");
    let cursor = opt(Some(session), "cursor").and_then(Value::as_f64);
    let cursor = cursor.unwrap_or(f64::NAN);
    let total = length_of(member(bundle, "workspaces")?)?.unwrap_or(0.0);
    let (ws, _) = entry_at(session, open.ws_index)?;
    let meta = member(ws, "meta")?.unwrap_or(&Value::Null);
    let mut paused = Map::new();
    paused.insert("state".into(), json!("paused"));
    paused.insert("importId".into(), json!(import_id));
    paused.insert("processed".into(), crate::js_num(cursor));
    paused.insert("total".into(), crate::js_num(total));
    paused.insert(
        "pause".into(),
        shape_pause(&open.hazard, open.ws_index, meta),
    );
    if let Some(log) = log {
        paused.insert("log".into(), log.clone());
    }
    let merged = opt(Some(session), "systemDone").is_some_and(js::truthy);
    if cursor == 0.0
        && log
            .and_then(Value::as_array)
            .is_none_or(|log| log.is_empty())
        && (!merged || nothing_to_merge(bundle))
    {
        paused.insert("nothingWritten".into(), json!(true));
    }
    Ok(Value::Object(paused))
}

/// The body of `advance`'s `try`.
fn run(session: &mut Value, import_id: &str) -> Result<Value, Thrown> {
    let merged = |session: &Value| opt(Some(session), "systemDone").is_some_and(js::truthy);
    if !merged(session) && nothing_to_merge(opt(Some(session), "bundle")) {
        set(session, "systemDone", json!(true));
        write_session(session)?;
    }
    // Every question first (GF698). A backup that can't be read to its end
    // fails below, where the TS does.
    if let Ok(Some(open)) = open_question(session) {
        if !merged(session) {
            check_system(opt(Some(session), "bundle"))?;
        }
        return paused(session, import_id, &open);
    }
    if !merged(session) {
        for (what, note) in merge_system(opt(Some(session), "bundle"))? {
            push_log(
                session,
                json!({"wsIndex": -1, "workspaceId": what, "action": "settings", "note": note}),
            )?;
        }
        set(session, "systemDone", json!(true));
        write_session(session)?;
    }

    loop {
        let total = length_of(member(opt(Some(session), "bundle"), "workspaces")?)?;
        let cursor = opt(Some(session), "cursor")
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN);
        // `cursor < undefined` is `false`.
        let Some(total) = total else { break };
        if !matches!(cursor.partial_cmp(&total), Some(std::cmp::Ordering::Less)) {
            break;
        }
        let existing = workspaces::list_raw().map_err(|e| Thrown::error(e.to_string()))?;
        let (ws, decision) = entry_at(session, cursor)?;
        let entry = match next_step(ws, decision, &existing)? {
            // Something changed here since the questions were asked.
            Step::Ask(hazard) => {
                let ws_index = cursor;
                return paused(session, import_id, &Question { hazard, ws_index });
            }
            Step::Skip => {
                let meta_id = member(member(ws, "meta")?, "id")?;
                json!({
                    "wsIndex": crate::js_num(cursor),
                    "workspaceId": meta_id.cloned().unwrap_or(Value::Null),
                    "action": "skipped",
                })
            }
            Step::Write {
                root_path,
                collision,
                shown,
                new_name,
            } => {
                let mut entry =
                    commit_workspace(ws, &root_path, collision, shown.as_ref(), new_name.as_ref())?;
                entry.insert("wsIndex".into(), crate::js_num(cursor));
                if collision == Collision::Create && kind_is(decision, "heal") {
                    entry.insert("action".into(), json!("healed"));
                }
                Value::Object(entry)
            }
        };
        push_log(session, entry)?;
        bump(session, cursor);
        write_session(session)?;
    }

    let cursor = opt(Some(session), "cursor").and_then(Value::as_f64);
    let total = length_of(member(member(Some(session), "bundle")?, "workspaces")?)?;
    let done = progress_done(import_id, cursor, total, opt(Some(session), "log").cloned());
    delete_session(import_id);
    Ok(done)
}

fn set(session: &mut Value, key: &str, v: Value) {
    if let Some(m) = session.as_object_mut() {
        m.insert(key.into(), v);
    }
}

fn bump(session: &mut Value, cursor: f64) {
    set(session, "cursor", crate::js_num(cursor + 1.0));
}

/// `session.log.push(entry)` — a session without a `log` array throws, as
/// the TS property read does.
fn push_log(session: &mut Value, entry: Value) -> Result<(), Thrown> {
    let log = session.as_object_mut().and_then(|m| m.get_mut("log"));
    match log {
        Some(Value::Array(items)) => {
            items.push(entry);
            Ok(())
        }
        Some(Value::Null) => Err(Thrown::type_error(
            "Cannot read properties of null (reading 'push')",
        )),
        None => Err(Thrown::type_error(
            "Cannot read properties of undefined (reading 'push')",
        )),
        Some(_) => Err(Thrown::type_error("session.log.push is not a function")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GF1028.
    #[test]
    fn settings_merge_without_breaking_servers_or_hooks() {
        let hook = |c: &str, t: i64| json!({ "type": "command", "command": c, "timeout": t });
        let here = json!({
            "mcpServers": {
                "s": { "command": "npx", "args": ["--allow", "/a", "--allow", "/b"] },
                "local": { "command": "l" },
            },
            "hooks": { "Stop": [{ "matcher": "", "hooks": [hook("a", 1), hook("mine", 1)] }] },
            "permissions": { "allow": ["x", "x"] },
        });
        assert_eq!(merge_settings(&here, &here), here);
        assert_eq!(merge_settings(&json!({}), &here), here);
        let other = json!({ "mcpServers": { "z": { "command": "z" } } });
        let both = merge_settings(&other, &here);
        assert_eq!(both["mcpServers"]["s"], here["mcpServers"]["s"]);

        let backup = json!({
            "mcpServers": {
                "s": { "command": "npx", "args": ["srv@2", "--allow", "/c"] },
                "new": { "command": "n" },
            },
            "hooks": {
                "Stop": [{ "hooks": [hook("a", 5), hook("b", 1)] }],
                "Start": [{ "hooks": [hook("c", 1)] }],
            },
            "permissions": { "allow": ["x", "y"] },
        });
        let want = json!({
            "mcpServers": {
                "s": { "command": "npx", "args": ["srv@2", "--allow", "/c"] },
                "local": { "command": "l" },
                "new": { "command": "n" },
            },
            "hooks": {
                "Stop": [
                    { "matcher": "", "hooks": [hook("a", 5), hook("mine", 1)] },
                    { "hooks": [hook("b", 1)] },
                ],
                "Start": [{ "hooks": [hook("c", 1)] }],
            },
            "permissions": { "allow": ["x", "x", "y"] },
        });
        assert_eq!(merge_settings(&here, &backup), want);
    }
}
