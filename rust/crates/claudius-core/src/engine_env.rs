//! `lib/server/engine-env.ts`: the env a session's engine sees — Claudius's
//! process env with the user-scope `settings.env` applied on top, as the
//! engine applies it. Project and local scopes are left out. Best-effort: an
//! unreadable settings file leaves the process env alone.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use crate::{node_path, paths};

/// Merge `process_env` with the `env` object from `<home>/.claude/settings.json`
/// (best-effort).
pub fn engine_env_from(
    mut process_env: HashMap<String, String>,
    home: &str,
) -> HashMap<String, String> {
    let settings_path = node_path::join(&[home, ".claude", "settings.json"]);
    if let Ok(bytes) = std::fs::read(Path::new(&settings_path))
        && let Ok(Value::Object(root)) =
            serde_json::from_slice::<Value>(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        && let Some(Value::Object(user_env)) = root.get("env")
    {
        for (k, v) in user_env {
            if let Some(s) = v.as_str() {
                process_env.insert(k.clone(), s.to_owned());
            }
        }
    }
    process_env
}

/// Process env + user-scope `~/.claude/settings.json` `env` block.
pub fn engine_env() -> HashMap<String, String> {
    let home = paths::home_dir().to_string_lossy().into_owned();
    engine_env_from(claudius_agent::process_env(), &home)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_user_settings_env_over_process_env() {
        let tmp = tempfile::tempdir().unwrap();
        let claude_dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::write(
            claude_dir.join("settings.json"),
            "\u{feff}{\"env\":{\"FOO\":\"from-settings\",\"ONLY_SETTINGS\":\"yes\",\"NUM\":42}}",
        )
        .unwrap();

        let mut proc_env = HashMap::new();
        proc_env.insert("FOO".into(), "from-process".into());
        proc_env.insert("KEEP".into(), "1".into());

        let merged = engine_env_from(proc_env, tmp.path().to_str().unwrap());
        assert_eq!(merged.get("FOO").map(String::as_str), Some("from-settings"));
        assert_eq!(merged.get("KEEP").map(String::as_str), Some("1"));
        assert_eq!(merged.get("ONLY_SETTINGS").map(String::as_str), Some("yes"));
        assert!(!merged.contains_key("NUM"));
    }

    #[test]
    fn falls_back_on_missing_or_corrupt_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let mut proc_env = HashMap::new();
        proc_env.insert("A".into(), "1".into());
        assert_eq!(
            engine_env_from(proc_env.clone(), tmp.path().to_str().unwrap()),
            proc_env
        );

        let claude_dir = tmp.path().join(".claude");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::write(claude_dir.join("settings.json"), "{not json").unwrap();
        assert_eq!(
            engine_env_from(proc_env.clone(), tmp.path().to_str().unwrap()),
            proc_env
        );
    }
}
