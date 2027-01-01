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
    let before = settings::read_settings(scope, cwd).unwrap_or_default();
    settings::write_settings_value(scope, cwd, next)?;
    let next = next.as_object().cloned().unwrap_or_default();
    for key in KEYS {
        let old = listed(&before, key);
        let added = listed(&next, key).into_iter().filter(|v| !old.contains(v));
        note(cwd, key, added.collect());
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
    note(cwd, "allow", rules.iter().filter_map(text).collect());
}

fn note(cwd: &str, key: &str, added: Vec<String>) {
    if added.is_empty() {
        return;
    }
    let path = file();
    let _ = std::fs::create_dir_all(paths::claudius_root());
    let _lock = store_lock::folder(&paths::claudius_root());
    let mut all = read();
    let project = all.entry(cwd.to_owned()).or_insert_with(|| json!({}));
    let mut list = project[key].as_array().cloned().unwrap_or_default();
    list.extend(added.into_iter().map(Value::String));
    project[key] = Value::Array(claudius_agent::js::dedupe(list));
    let text = format!("{:#}\n", Value::Object(all));
    if let Err(e) = atomic_write::replace(&path.to_string_lossy(), &text) {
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
