//! The allow rules and extra folders someone added to a project through
//! Claudius (GF475).
//!
//! Claude Code leaves `permissions.allow` and `additionalDirectories` of a
//! project's `.claude/settings.json` out in a folder that was never trusted
//! in a terminal, because a repository could bring them along. What a person
//! added here is their own choice, so it is noted in Claudius's own folder
//! and given to each new chat directly, for as long as the project's settings
//! still have it. Entries the repository brought are never passed on, and the
//! folder isn't marked as trusted.

use std::path::PathBuf;

use serde_json::{Map, Value, json};

use crate::settings::{self, Scope, SettingsError};
use crate::{atomic_write, paths, store_lock};

const KEYS: [&str; 2] = ["allow", "additionalDirectories"];

fn file() -> PathBuf {
    paths::claudius_root().join("project-grants.json")
}

fn read() -> Map<String, Value> {
    let bytes = std::fs::read(file()).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// The strings `settings` has under `permissions.<key>`.
fn listed(settings: &Map<String, Value>, key: &str) -> Vec<String> {
    let list = settings.get("permissions").and_then(|p| p.get(key));
    let strings = list.and_then(Value::as_array).into_iter().flatten();
    strings
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// [`settings::write_settings_value`] of what a person saved, noting what it
/// adds to a project.
pub fn write(scope: Scope, cwd: &str, next: &Value) -> Result<(), SettingsError> {
    if scope != Scope::Project {
        return settings::write_settings_value(scope, cwd, next);
    }
    // What a file held that can't be read isn't known, so nothing counts as
    // added to it.
    let before = settings::read_settings(scope, cwd).ok();
    settings::write_settings_value(scope, cwd, next)?;
    let next = next.as_object().cloned().unwrap_or_default();
    for key in KEYS {
        let now = listed(&next, key);
        let added = match &before {
            Some(before) => {
                let old = listed(before, key);
                now.iter().filter(|v| !old.contains(v)).cloned().collect()
            }
            None => Vec::new(),
        };
        // One removed here is not granted again if the repository brings it.
        note(cwd, key, added, |v| now.iter().any(|n| n == v));
    }
    Ok(())
}

/// "Always allow" for the project: Claude Code writes the rules itself.
pub fn note_rules(cwd: &str, rules: &[Value]) {
    let text = |r: &Value| {
        let tool = r["toolName"].as_str()?;
        Some(match r["ruleContent"].as_str().filter(|c| !c.is_empty()) {
            Some(content) => {
                let content = content.replace('\\', "\\\\");
                format!(
                    "{tool}({})",
                    content.replace('(', "\\(").replace(')', "\\)")
                )
            }
            None => tool.to_owned(),
        })
    };
    note(
        cwd,
        "allow",
        rules.iter().filter_map(text).collect(),
        |_| true,
    );
}

/// Adds to what was granted in `cwd`, and keeps of it what `keep` says.
/// Folders added to the project here. The project may list them already.
pub fn note_folders(cwd: &str, dirs: &[Value]) {
    let dirs = dirs.iter().filter_map(|d| d.as_str().map(str::to_owned));
    note(cwd, KEYS[1], dirs.collect(), |_| true);
}

/// Whether `dir`, as the project lists it, was added here.
pub fn has_folder(cwd: &str, dir: &str) -> bool {
    let all = read();
    let list = all.get(cwd).and_then(|p| p.get(KEYS[1]));
    list.and_then(Value::as_array)
        .is_some_and(|l| l.iter().any(|d| d == dir))
}

fn note(cwd: &str, key: &str, added: Vec<String>, keep: impl Fn(&str) -> bool) {
    let root = paths::claudius_root();
    let old = |all: &Map<String, Value>| {
        let list = all.get(cwd).and_then(|p| p.get(key));
        list.and_then(Value::as_array).cloned().unwrap_or_default()
    };
    if added.is_empty() && old(&read()).is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(&root);
    let _lock = store_lock::folder(&root);
    let mut all = read();
    let before = old(&all);
    let mut list = before.clone();
    list.retain(|v| v.as_str().is_some_and(&keep));
    list.extend(added.into_iter().map(Value::String));
    let list = claudius_agent::js::dedupe(list);
    if list == before {
        return;
    }
    let project = all.entry(cwd.to_owned()).or_insert_with(|| json!({}));
    project[key] = Value::Array(list);
    let text = format!("{:#}\n", Value::Object(all));
    if let Err(e) = atomic_write::replace(&file().to_string_lossy(), &text) {
        tracing::warn!(target: crate::log::API, "[project-grants] {e:?}");
    }
}

/// The allow rules and folders to give a new chat in `cwd`.
pub fn for_chat(cwd: &str) -> [Vec<String>; 2] {
    let all = read();
    let Some(granted) = all.get(cwd) else {
        return Default::default();
    };
    let now = settings::read_settings(Scope::Project, cwd).unwrap_or_default();
    KEYS.map(|key| {
        let mut list = listed(&now, key);
        let of = granted.get(key).and_then(Value::as_array);
        list.retain(|v| of.is_some_and(|g| g.iter().any(|g| g == v.as_str())));
        list
    })
}
