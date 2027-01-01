//! Instruction files from outside a project that Claude Code doesn't load
//! until someone agrees to them (GF1086): a `.claude/rules` link to such a
//! file, and an `@` import of one. It asks only in an interactive terminal
//! session, never in a chat here, and a linked rule with `paths` isn't loaded
//! even then. Claudius says so and never agrees for anyone.

use std::collections::HashSet;
use std::path::Path;

use crate::claudemd::{self, ClaudeMdScope};
use crate::node_fs;
use crate::node_path;
use crate::rules::{self, RuleScope};

/// Import hops Claude Code follows.
const HOPS: usize = 5;

/// What isn't loaded in the project at `cwd`, as its files name it.
pub fn not_loaded(home: &str, cwd: &str) -> Vec<String> {
    let approved = approved(home, cwd);
    let Some(root) = real(cwd) else {
        return Vec::new();
    };
    let outside = |path: &str| {
        real(path)
            .filter(|p| *p != root && !p.starts_with(&format!("{}/", root.trim_end_matches('/'))))
    };
    let mut found = Vec::new();
    for rule in rules::list_rules(home, RuleScope::Project, Some(cwd)).unwrap_or_default() {
        let path = node_path::join(&[cwd, ".claude", "rules", &rule.name]);
        if outside(&path).is_none() {
            continue;
        }
        let text = rules::read_rule(home, RuleScope::Project, &rule.name, Some(cwd));
        if !approved || text.is_ok_and(|t| t.is_some_and(|t| has_paths(&t))) {
            found.push(format!(".claude/rules/{}", rule.name));
        }
    }
    if approved {
        return found;
    }
    for scope in ClaudeMdScope::ALL {
        if matches!(scope, ClaudeMdScope::User) {
            continue;
        }
        let Ok(file) = claudemd::read_scope(home, scope, cwd) else {
            continue;
        };
        let mut todo = vec![(file.content, node_path::dirname(&file.path), 0)];
        let mut seen = HashSet::new();
        while let Some((text, dir, hops)) = todo.pop() {
            for import in text.split('\n').filter_map(claudemd::import_path_from_line) {
                let path = match import.strip_prefix("~/") {
                    Some(rest) => node_path::join(&[home, rest]),
                    None => node_path::resolve(&[&dir, import]),
                };
                if hops == HOPS || !seen.insert(path.clone()) {
                    continue;
                }
                if outside(&path).is_some() {
                    found.push(format!("@{import}"));
                } else if let Ok(bytes) = node_fs::read(&path) {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    todo.push((text, node_path::dirname(&path), hops + 1));
                }
            }
        }
    }
    found
}

fn real(path: &str) -> Option<String> {
    let real = std::fs::canonicalize(path).ok()?;
    Some(real.to_string_lossy().into_owned())
}

/// Front matter with a `paths` field.
fn has_paths(text: &str) -> bool {
    let mut lines = text.lines();
    lines.next().is_some_and(|l| l.trim_end() == "---")
        && lines
            .take_while(|l| l.trim_end() != "---")
            .any(|l| l.starts_with("paths:"))
}

/// Whether someone agreed to this project's outside files:
/// `hasClaudeMdExternalIncludesApproved` in Claude Code's own config.
fn approved(home: &str, cwd: &str) -> bool {
    let config = global_config(home);
    // Claude Code names a project by its repository's top folder.
    let mut names = vec![cwd.to_owned()];
    names.extend(real(cwd));
    let top = names.last().and_then(|p| {
        let top = Path::new(p).ancestors().find(|a| a.join(".git").exists())?;
        Some(top.to_string_lossy().into_owned())
    });
    names.extend(top);
    names
        .iter()
        .any(|n| config["projects"][n.as_str()]["hasClaudeMdExternalIncludesApproved"] == true)
}

/// Whether someone told Claude Code to trust the project at `cwd`, or a
/// folder it is in: `hasTrustDialogAccepted`.
pub(crate) fn trusted(home: &str, cwd: &str) -> bool {
    let config = global_config(home);
    let says = |p: &Path| {
        config["projects"][p.to_string_lossy().as_ref()]["hasTrustDialogAccepted"] == true
    };
    Path::new(cwd).ancestors().any(says)
        || real(cwd).is_some_and(|r| Path::new(&r).ancestors().any(says))
}

fn global_config(home: &str) -> serde_json::Value {
    let dir = std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|d| !d.is_empty());
    let file = node_path::join(&[dir.as_deref().unwrap_or(home), ".claude.json"]);
    node_fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
