//! `lib/server/rules.ts`: plain-text CRUD for Claude Code rule files,
//! `<dir>/*.md` under `homedir()/.claude/rules` (user scope) or
//! `<cwd>/.claude/rules` (project scope; the cwd must be absolute, via
//! safe-path.ts `assertAbsoluteUserPath`). A rule's text is the body as it
//! was sent: no front matter, no index. Replayed against the TS in
//! `tests/memory_golden.rs`.
//!
//! Names pass `^[\w.\-]+\.md$` before the scope's directory is worked out
//! (so a bad name wins over a bad cwd), except in [`list_rules`]. Each call
//! then checks, right before its fs call, that the resolved target sits
//! under the resolved directory. Symlinks are followed (reads, edits,
//! listings), as in TS; a create is exclusive, so it never goes through an
//! existing entry.

use crate::auto_memory::{self, MemoryFile, Outcome, Refusal, Thrown, Written};
use crate::claude_config_dir;
use crate::node_fs;
use crate::text_encoding::{self, Detected};
use crate::{node_path, real_place, safe_path, save_guard};

/// `RuleScope`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleScope {
    User,
    Project,
}

impl RuleScope {
    /// `"user"` / `"project"`, as the route takes them.
    pub fn parse(s: &str) -> Option<RuleScope> {
        match s {
            "user" => Some(RuleScope::User),
            "project" => Some(RuleScope::Project),
            _ => None,
        }
    }
}

/// `isValidRuleFilename(name)`: the auto-memory name rule.
pub fn is_valid_rule_filename(name: &str) -> bool {
    auto_memory::is_valid_memory_filename(name)
}

/// `rulesDir(scope, projectCwd)` under `home` (`homedir()`).
pub fn rules_dir(home: &str, scope: RuleScope, cwd: Option<&str>) -> Result<String, Thrown> {
    match scope {
        RuleScope::User => Ok(node_path::join(&[
            &claude_config_dir::user_claude_dir(home),
            "rules",
        ])),
        RuleScope::Project => match cwd.filter(|c| !c.is_empty()) {
            None => Err(Thrown::PathInjection(
                "project scope requires an absolute cwd".into(),
            )),
            Some(cwd) => Ok(node_path::join(&[
                &safe_path::assert_absolute_user_path(cwd)
                    .map_err(|m| Thrown::PathInjection(m.into()))?,
                ".claude",
                "rules",
            ])),
        },
    }
}

/// `listRules(scope, projectCwd)`.
pub fn list_rules(
    home: &str,
    scope: RuleScope,
    cwd: Option<&str>,
) -> Result<Vec<MemoryFile>, Thrown> {
    let dir = rules_dir(home, scope, cwd)?;
    Ok(auto_memory::list_md_files(&dir, true)?)
}

/// `RuleContent` returned by [`read_rule_detailed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleContent {
    pub content: String,
    /// False when the file's encoding can't be written back — a save is refused (409).
    pub editable: bool,
    /// The text-encoding helper's reason, set when `editable` is false.
    pub read_only_reason: Option<String>,
}

/// `readRuleDetailed(scope, name, projectCwd)`: `readRule` plus whether the
/// file can be saved back without converting its encoding (CC 2.1.335).
pub fn read_rule_detailed(
    home: &str,
    scope: RuleScope,
    name: &str,
    cwd: Option<&str>,
) -> Result<Option<RuleContent>, Thrown> {
    if !is_valid_rule_filename(name) {
        return Ok(None);
    }
    let base = node_path::resolve(&[&rules_dir(home, scope, cwd)?]);
    let target = node_path::resolve(&[&base, name]);
    if !target.starts_with(&format!("{base}/")) {
        return Ok(None);
    }
    let bytes = match node_fs::read_file(&target) {
        Ok(b) => b,
        Err(e) if e.is_not_found() => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    match text_encoding::detect(&bytes) {
        Detected::Editable(enc) => Ok(Some(RuleContent {
            content: text_encoding::decode_text(&bytes, enc).unwrap_or_default(),
            editable: true,
            read_only_reason: None,
        })),
        Detected::Unsupported(guess) => Ok(Some(RuleContent {
            content: text_encoding::decode_preview(&bytes, guess),
            editable: false,
            read_only_reason: Some(guess.reason().to_owned()),
        })),
    }
}

/// `readRule(scope, name, projectCwd)`: `None` for an invalid name or a
/// missing file.
pub fn read_rule(
    home: &str,
    scope: RuleScope,
    name: &str,
    cwd: Option<&str>,
) -> Result<Option<String>, Thrown> {
    Ok(read_rule_detailed(home, scope, name, cwd)?.map(|r| r.content))
}

/// The Rules editor was answered with this file (see [`save_guard`]).
pub fn opened(home: &str, scope: RuleScope, name: &str, cwd: Option<&str>, content: &str) {
    if let Ok(dir) = rules_dir(home, scope, cwd) {
        save_guard::opened(
            &guard_key(&node_path::resolve(&[&dir, name])),
            Some(content),
        );
    }
}

/// What [`save_guard`] knows the Rules editor's copy of a file by.
fn guard_key(path: &str) -> String {
    format!("rule:{path}")
}

/// Why a project's rule isn't changed: its rules folder is somewhere else.
/// A rule that is itself a link can still be edited.
fn elsewhere(scope: RuleScope, base: &str, name: &str, cwd: Option<&str>) -> Option<String> {
    let cwd = cwd.filter(|_| scope == RuleScope::Project)?;
    real_place::outside_project(
        cwd,
        &node_path::resolve(&[base, name]),
        real_place::Change::Entry,
    )
}

/// `writeRule(scope, name, body, projectCwd, overwrite)`: a create (409
/// when the name exists) or, with `overwrite`, an edit of an existing file
/// (404 when it doesn't, 409 when its encoding can't be round-tripped, or
/// when it changed since it was opened (GF368; `base_hash` is the request's
/// `baseHash`)). The directory is made either way, unless the project's own
/// folder is gone (GF896).
pub fn write_rule(
    home: &str,
    scope: RuleScope,
    name: &str,
    body: &str,
    cwd: Option<&str>,
    overwrite: bool,
    base_hash: Option<&str>,
) -> Outcome<Written> {
    if !is_valid_rule_filename(name) {
        return Ok(Err(Refusal::new(400, "invalid filename")));
    }
    let base = node_path::resolve(&[&rules_dir(home, scope, cwd)?]);
    if scope == RuleScope::Project
        && let Some(gone) = cwd.and_then(save_guard::folder_gone)
    {
        return Ok(Err(Refusal::new(400, gone)));
    }
    if let Some(why) = elsewhere(scope, &base, name, cwd) {
        return Ok(Err(Refusal::new(400, why)));
    }
    node_fs::mkdir_recursive(&base, 0o777)?;
    let target = node_path::resolve(&[&base, name]);
    if !target.starts_with(&format!("{base}/")) {
        return Ok(Err(Refusal::new(400, "invalid path")));
    }
    let written = || Written {
        name: name.to_owned(),
        path: target.clone(),
    };
    if overwrite {
        let existing = match node_fs::read_file(&target) {
            Ok(bytes) => bytes,
            Err(e) => {
                return Ok(Err(if e.is_not_found() {
                    Refusal::new(404, "not found")
                } else {
                    Refusal::new(500, e.message)
                }));
            }
        };
        let encoding = match text_encoding::detect(&existing) {
            Detected::Editable(enc) => enc,
            Detected::Unsupported(guess) => {
                return Ok(Err(Refusal::new(409, guess.reason())));
            }
        };
        let current = text_encoding::decode_text(&existing, encoding).unwrap_or_default();
        if let Err(stale) = save_guard::check(&guard_key(&target), Some(&current), body, base_hash)
        {
            return Ok(Err(stale));
        }
        if let Err(e) = auto_memory::write_encoded(&target, body, encoding, &base) {
            return Ok(Err(Refusal::new(500, e.message)));
        }
        save_guard::saved(&guard_key(&target), body, encoding);
        return Ok(Ok(written()));
    }
    if let Err(e) = auto_memory::write_new(&target, body) {
        return Ok(Err(if e.code.as_deref() == Some("EEXIST") {
            Refusal::new(409, "file already exists")
        } else {
            Refusal::new(500, e.message)
        }));
    }
    Ok(Ok(written()))
}

/// `deleteRule(scope, name, projectCwd)`.
pub fn delete_rule(home: &str, scope: RuleScope, name: &str, cwd: Option<&str>) -> Outcome<()> {
    if !is_valid_rule_filename(name) {
        return Ok(Err(Refusal::new(400, "invalid filename")));
    }
    let base = node_path::resolve(&[&rules_dir(home, scope, cwd)?]);
    let target = node_path::resolve(&[&base, name]);
    if !target.starts_with(&format!("{base}/")) {
        return Ok(Err(Refusal::new(400, "invalid path")));
    }
    if let Some(why) = elsewhere(scope, &base, name, cwd) {
        return Ok(Err(Refusal::new(400, why)));
    }
    if let Err(e) = auto_memory::unlink(&target) {
        return Ok(Err(if e.is_not_found() {
            Refusal::new(404, "not found")
        } else {
            Refusal::new(500, e.message)
        }));
    }
    save_guard::forget(&guard_key(&target));
    Ok(Ok(()))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn list_rules_skips_dangling_and_directory_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let rules = root.join(".claude/rules");
        std::fs::create_dir_all(&rules).unwrap();

        std::fs::write(rules.join("real.md"), "# real\n").unwrap();
        std::fs::create_dir(rules.join("dir.md")).unwrap();
        let target_dir = root.join("some-dir");
        std::fs::create_dir(&target_dir).unwrap();
        std::os::unix::fs::symlink(&target_dir, rules.join("link-dir.md")).unwrap();
        std::os::unix::fs::symlink(root.join("nonexistent"), rules.join("dangling.md")).unwrap();
        let target_file = root.join("linked-target.md");
        std::fs::write(&target_file, "# linked\n").unwrap();
        std::os::unix::fs::symlink(&target_file, rules.join("link-file.md")).unwrap();

        let home = root.join("home").to_string_lossy().to_string();
        let cwd = root.to_string_lossy().to_string();
        let listed = list_rules(&home, RuleScope::Project, Some(&cwd)).unwrap();
        let mut names: Vec<String> = listed.into_iter().map(|f| f.name).collect();
        names.sort();
        assert_eq!(names, vec!["link-file.md", "real.md"]);
    }

    #[test]
    fn read_rule_detailed_and_encoding_preserving_patch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let rules = root.join(".claude/rules");
        std::fs::create_dir_all(&rules).unwrap();
        let home = root.join("home").to_string_lossy().to_string();
        let cwd = root.to_string_lossy().to_string();

        // UTF-8 BOM preserved on overwrite
        let bom_path = rules.join("bom.md");
        std::fs::write(&bom_path, [0xef, 0xbb, 0xbf, b'a', b'b']).unwrap();
        let detailed = read_rule_detailed(&home, RuleScope::Project, "bom.md", Some(&cwd))
            .unwrap()
            .unwrap();
        assert!(detailed.editable);
        assert_eq!(detailed.content, "ab");
        assert!(detailed.read_only_reason.is_none());
        let res = write_rule(
            &home,
            RuleScope::Project,
            "bom.md",
            "xy",
            Some(&cwd),
            true,
            None,
        )
        .unwrap();
        assert!(res.is_ok());
        assert_eq!(
            std::fs::read(&bom_path).unwrap(),
            [0xef, 0xbb, 0xbf, b'x', b'y']
        );

        // Legacy Windows-1252 opens read-only and refuses overwrite with 409
        let legacy_path = rules.join("legacy.md");
        let legacy_bytes = b"caf\xe9".to_vec();
        std::fs::write(&legacy_path, &legacy_bytes).unwrap();
        let detailed = read_rule_detailed(&home, RuleScope::Project, "legacy.md", Some(&cwd))
            .unwrap()
            .unwrap();
        assert!(!detailed.editable);
        assert_eq!(detailed.content, "caf\u{e9}");
        assert!(detailed.read_only_reason.is_some());
        let refused = write_rule(
            &home,
            RuleScope::Project,
            "legacy.md",
            "new",
            Some(&cwd),
            true,
            None,
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(refused.status, 409);
        assert_eq!(std::fs::read(&legacy_path).unwrap(), legacy_bytes);
    }
}
