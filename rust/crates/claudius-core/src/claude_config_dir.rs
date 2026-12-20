//! `lib/server/claude-config-dir.ts`: `CLAUDE_CONFIG_DIR` resolution and
//! notices for the user `CLAUDE.md` and user rules.
//!
//! - [`user_claude_dir`]: `$CLAUDE_CONFIG_DIR` resolved when non-empty and
//!   non-whitespace, else `<home>/.claude` (CC 2.1.334 / 2.1.347).
//! - [`config_dir_tilde`]: detects a `CLAUDE_CONFIG_DIR` starting with `~`
//!   (not expanded by the shell inside quotes/env files or by the engine),
//!   returning the trimmed value and, for `~` / `~/…`, the suggested absolute
//!   path under `home` (CC 2.1.352).
//! - [`stranded_default_instructions`]: returns `~/.claude/CLAUDE.md` and/or
//!   `~/.claude/rules/` when `CLAUDE_CONFIG_DIR` points elsewhere and those
//!   default files exist without being linked into the override dir
//!   (CC 2.1.349).

use std::path::Path;

use claudius_agent::js;
use serde_json::{Map, Value};

use crate::node_path;

/// `CLAUDE_CONFIG_DIR` env var name.
pub const CLAUDE_CONFIG_DIR_ENV: &str = "CLAUDE_CONFIG_DIR";

/// Result of [`config_dir_tilde`]: `{ value, suggested? }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigDirTilde {
    pub value: String,
    pub suggested: Option<String>,
}

impl ConfigDirTilde {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("value".into(), Value::String(self.value.clone()));
        if let Some(suggested) = &self.suggested {
            m.insert("suggested".into(), Value::String(suggested.clone()));
        }
        Value::Object(m)
    }
}

/// `userClaudeDir()` with an explicit `CLAUDE_CONFIG_DIR` value (for tests).
pub fn user_claude_dir_with(home: &str, env_override: Option<&str>) -> String {
    if let Some(override_val) = env_override
        && !js::trim(override_val).is_empty()
    {
        return node_path::resolve(&[override_val]);
    }
    node_path::join(&[home, ".claude"])
}

/// `userClaudeDir()` reading `CLAUDE_CONFIG_DIR` from the process environment.
pub fn user_claude_dir(home: &str) -> String {
    let env_val = std::env::var(CLAUDE_CONFIG_DIR_ENV).ok();
    user_claude_dir_with(home, env_val.as_deref())
}

/// `configDirTilde()` with an explicit `CLAUDE_CONFIG_DIR` value (for tests).
pub fn config_dir_tilde_with(home: &str, env_override: Option<&str>) -> Option<ConfigDirTilde> {
    let raw = js::trim(env_override?);
    if raw.is_empty() || !raw.starts_with('~') {
        return None;
    }
    let rest = &raw[1..];
    if rest.is_empty() || rest.starts_with('/') {
        Some(ConfigDirTilde {
            value: raw.to_owned(),
            suggested: Some(node_path::join(&[home, rest])),
        })
    } else {
        Some(ConfigDirTilde {
            value: raw.to_owned(),
            suggested: None,
        })
    }
}

/// `configDirTilde()` reading `CLAUDE_CONFIG_DIR` from the process environment.
pub fn config_dir_tilde(home: &str) -> Option<ConfigDirTilde> {
    let env_val = std::env::var(CLAUDE_CONFIG_DIR_ENV).ok();
    config_dir_tilde_with(home, env_val.as_deref())
}

fn real_or_resolved(p: &str) -> String {
    match std::fs::canonicalize(p) {
        Ok(real) => real.to_string_lossy().into_owned(),
        Err(_) => node_path::resolve(&[p]),
    }
}

/// Recursively check whether `dir` (following a symlink on `dir` itself, like
/// `fs.readdir(dir, { recursive: true })`, and descending only into real
/// subdirectories) contains any entry whose name ends with `.md`
/// (case-insensitively).
fn has_markdown_entry_recursive(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut stack: Vec<std::path::PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().to_lowercase().ends_with(".md") {
            return true;
        }
        if let Ok(ft) = entry.file_type()
            && ft.is_dir()
        {
            stack.push(entry.path());
        }
    }
    while let Some(sub) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&sub) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().to_lowercase().ends_with(".md") {
                return true;
            }
            if let Ok(ft) = entry.file_type()
                && ft.is_dir()
            {
                stack.push(entry.path());
            }
        }
    }
    false
}

/// `strandedDefaultInstructions()` with an explicit `CLAUDE_CONFIG_DIR` value.
pub fn stranded_default_instructions_with(home: &str, env_override: Option<&str>) -> Vec<String> {
    let Some(override_val) = env_override else {
        return Vec::new();
    };
    if js::trim(override_val).is_empty() {
        return Vec::new();
    }
    let default_dir = node_path::join(&[home, ".claude"]);
    let override_dir = user_claude_dir_with(home, Some(override_val));
    if real_or_resolved(&override_dir) == real_or_resolved(&default_dir) {
        return Vec::new();
    }
    let linked = |name: &str| {
        real_or_resolved(&node_path::join(&[&override_dir, name]))
            == real_or_resolved(&node_path::join(&[&default_dir, name]))
    };

    let mut out = Vec::new();
    let claude_md = node_path::join(&[&default_dir, "CLAUDE.md"]);
    if let Ok(st) = std::fs::metadata(&claude_md)
        && st.is_file()
        && !linked("CLAUDE.md")
    {
        out.push("~/.claude/CLAUDE.md".to_owned());
    }
    let rules_dir = node_path::join(&[&default_dir, "rules"]);
    if has_markdown_entry_recursive(Path::new(&rules_dir)) && !linked("rules") {
        out.push("~/.claude/rules/".to_owned());
    }
    out
}

/// `strandedDefaultInstructions()` reading `CLAUDE_CONFIG_DIR` from the process
/// environment.
pub fn stranded_default_instructions(home: &str) -> Vec<String> {
    let env_val = std::env::var(CLAUDE_CONFIG_DIR_ENV).ok();
    stranded_default_instructions_with(home, env_val.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_claude_dir_falls_back_on_missing_or_blank() {
        assert_eq!(user_claude_dir_with("/Users/me", None), "/Users/me/.claude");
        assert_eq!(
            user_claude_dir_with("/Users/me", Some("")),
            "/Users/me/.claude"
        );
        assert_eq!(
            user_claude_dir_with("/Users/me", Some("   \t\n ")),
            "/Users/me/.claude"
        );
        assert_eq!(
            user_claude_dir_with("/Users/me", Some("/custom/cc")),
            "/custom/cc"
        );
        assert_eq!(
            user_claude_dir_with("/Users/me", Some("/custom/cc/../other")),
            "/custom/other"
        );
    }

    #[test]
    fn config_dir_tilde_detects_tilde_forms() {
        assert_eq!(config_dir_tilde_with("/Users/me", None), None);
        assert_eq!(config_dir_tilde_with("/Users/me", Some("")), None);
        assert_eq!(config_dir_tilde_with("/Users/me", Some("/abs/path")), None);
        assert_eq!(
            config_dir_tilde_with("/Users/me", Some("  ~/cc  ")),
            Some(ConfigDirTilde {
                value: "~/cc".into(),
                suggested: Some("/Users/me/cc".into()),
            })
        );
        assert_eq!(
            config_dir_tilde_with("/Users/me", Some("~")),
            Some(ConfigDirTilde {
                value: "~".into(),
                suggested: Some("/Users/me".into()),
            })
        );
        assert_eq!(
            config_dir_tilde_with("/Users/me", Some("~alice/cc")),
            Some(ConfigDirTilde {
                value: "~alice/cc".into(),
                suggested: None,
            })
        );
    }

    #[cfg(unix)]
    #[test]
    fn stranded_default_instructions_reports_unlinked_files_and_clears_when_linked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        let default_dir = home.join(".claude");
        let override_dir = root.join("override");
        std::fs::create_dir_all(default_dir.join("rules/nested")).unwrap();
        std::fs::create_dir_all(&override_dir).unwrap();

        let home_s = home.to_string_lossy().to_string();
        let override_s = override_dir.to_string_lossy().to_string();

        // Empty default dir -> nothing stranded.
        assert_eq!(
            stranded_default_instructions_with(&home_s, Some(&override_s)),
            Vec::<String>::new()
        );

        // Unset or pointing to default dir -> nothing stranded.
        std::fs::write(default_dir.join("CLAUDE.md"), "# hi\n").unwrap();
        std::fs::write(default_dir.join("rules/nested/STYLE.MD"), "# style\n").unwrap();
        assert_eq!(
            stranded_default_instructions_with(&home_s, None),
            Vec::<String>::new()
        );
        assert_eq!(
            stranded_default_instructions_with(&home_s, Some(&default_dir.to_string_lossy())),
            Vec::<String>::new()
        );

        // Pointing elsewhere -> both stranded.
        assert_eq!(
            stranded_default_instructions_with(&home_s, Some(&override_s)),
            vec!["~/.claude/CLAUDE.md", "~/.claude/rules/"]
        );

        // Symlinked CLAUDE.md clears CLAUDE.md, leaving only rules/.
        std::os::unix::fs::symlink(
            default_dir.join("CLAUDE.md"),
            override_dir.join("CLAUDE.md"),
        )
        .unwrap();
        assert_eq!(
            stranded_default_instructions_with(&home_s, Some(&override_s)),
            vec!["~/.claude/rules/"]
        );

        // Symlinked rules clears rules/ too.
        std::os::unix::fs::symlink(default_dir.join("rules"), override_dir.join("rules")).unwrap();
        assert_eq!(
            stranded_default_instructions_with(&home_s, Some(&override_s)),
            Vec::<String>::new()
        );

        // Symlinked override dir pointing to default dir -> nothing stranded.
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&default_dir, &alias).unwrap();
        assert_eq!(
            stranded_default_instructions_with(&home_s, Some(&alias.to_string_lossy())),
            Vec::<String>::new()
        );
    }
}
