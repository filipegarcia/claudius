//! Claude Code's own output styles (2.1.358; code.claude.com/docs/en/output-styles).
//! The TS (`lib/shared/output-styles.ts`) offers "explanatory" and "concise",
//! which the settings file spells with a capital, "developer", which there
//! isn't, and neither Proactive nor Learning (GF843).

use serde_json::json;

use crate::settings::{self, Scope};

/// As `outputStyle` in a settings file spells them.
pub const BUILT_IN: [&str; 5] = ["default", "Proactive", "Concise", "Explanatory", "Learning"];

/// What the picker shows under a name.
pub fn description(name: &str) -> &'static str {
    match name {
        "default" => "Claude's standard responses.",
        "Proactive" => "Starts right away and makes routine decisions without asking.",
        "Concise" => "Shorter responses that get to the point.",
        "Explanatory" => "Adds educational insights about the choices it makes while working.",
        "Learning" => "Explains its choices and leaves small pieces of code for you to write.",
        _ => "Custom output style.",
    }
}

/// The style `name` means: the one of `available` with just that name, else
/// with that name in other case, else a built-in one.
pub fn resolve(name: &str, available: &[String]) -> Option<String> {
    let exact = || available.iter().find(|s| *s == name);
    let close = || available.iter().find(|s| s.eq_ignore_ascii_case(name));
    exact()
        .or_else(close)
        .cloned()
        .or_else(|| built_in(name).map(str::to_owned))
}

/// The built-in style that `name` is, in any case.
pub fn built_in(name: &str) -> Option<&'static str> {
    BUILT_IN.into_iter().find(|s| s.eq_ignore_ascii_case(name))
}

/// A style of the user's own in the file `<name>.md`.
fn is_custom(name: &str, cwd: &str) -> bool {
    let dirs = [
        crate::paths::claude_home().join("output-styles"),
        std::path::Path::new(cwd).join(".claude/output-styles"),
    ];
    let file = format!("{name}.md");
    dirs.iter().any(|dir| {
        let names = std::fs::read_dir(dir).into_iter().flatten().flatten();
        names.into_iter().any(|e| e.file_name() == file.as_str())
    })
}

/// Before a chat starts: what an earlier Claudius saved in lowercase, spelled
/// as Claude Code reads it. Only in the files that are the user's own; the
/// project's may be under version control. Best effort.
pub fn repair_saved(cwd: &str) {
    for scope in [Scope::Local, Scope::User] {
        let wrong = |style: Option<&serde_json::Value>| {
            let name = style?.as_str()?;
            let right = built_in(name).filter(|right| *right != name)?;
            (name == right.to_ascii_lowercase() && !is_custom(name, cwd)).then_some(right)
        };
        let saved = settings::read_settings_js(scope, cwd).ok().flatten();
        if saved.is_none_or(|s| wrong(s.get("outputStyle")).is_none()) {
            continue;
        }
        settings::with_settings_lock(scope, cwd, || {
            let Ok(mut now) = settings::read_for_save_map(scope, cwd) else {
                return;
            };
            if let Some(right) = wrong(now.get("outputStyle")) {
                now.insert("outputStyle".into(), json!(right));
                let _ = settings::write_settings(scope, cwd, &now);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_as_claude_code_spells_it() {
        let all = ["default", "Concise", "plug:Mine", "concise"].map(str::to_owned);
        let found = |name: &str, n: usize| resolve(name, &all[..n]);
        assert_eq!(found("concise", 3).as_deref(), Some("Concise"));
        assert_eq!(found("concise", 4).as_deref(), Some("concise"), "their own");
        assert_eq!(found("PLUG:mine", 3).as_deref(), Some("plug:Mine"));
        assert_eq!(found("learning", 3).as_deref(), Some("Learning"));
        assert_eq!(found("developer", 3), None);
    }
}
