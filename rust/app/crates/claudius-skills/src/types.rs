//! The JSON the Skills page reads (`SkillFile`, `lib/server/skills.ts:28`),
//! the labels and texts it shows, and the per-row helpers it runs:
//! `skillMdName` / `ignoredSkillMdName` (`lib/shared/skill-names.ts:110`,
//! `:128`), the search's haystack (page.tsx:250) and the `IgnoredMdName`
//! edge-space tokens (page.tsx:45).

use claudius_agent::js;
use claudius_core::skill_names;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization as _;

/// `SkillScope` (skills.ts:26).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SkillScope {
    User,
    Project,
}

impl SkillScope {
    pub fn as_str(self) -> &'static str {
        match self {
            SkillScope::User => "user",
            SkillScope::Project => "project",
        }
    }

    pub fn parse(s: &str) -> Option<SkillScope> {
        match s {
            "user" => Some(SkillScope::User),
            "project" => Some(SkillScope::Project),
            _ => None,
        }
    }

    /// `SCOPE_LABELS[scope]` (page.tsx:14).
    pub fn label(self) -> &'static str {
        match self {
            SkillScope::User => "User (~/.claude/skills)",
            SkillScope::Project => "Project (.claude/skills)",
        }
    }
}

/// The header's `ScopeToggle` (components/nav/ScopeToggle.tsx:6): which
/// skill scope the page shows (page.tsx:139: `account` the user scope,
/// `workspace` the project one). `useState<IaScope>("workspace")`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IaScope {
    #[default]
    Workspace,
    Account,
}

impl IaScope {
    /// The skill scope this side shows.
    pub fn skill_scope(self) -> SkillScope {
        match self {
            IaScope::Account => SkillScope::User,
            IaScope::Workspace => SkillScope::Project,
        }
    }

    /// The toggle's labels (`workspaceLabel` / `accountLabel` defaults).
    pub fn label(self) -> &'static str {
        match self {
            IaScope::Workspace => "Workspace",
            IaScope::Account => "Account",
        }
    }
}

/// A `SkillFile` as `GET /api/skills` sends it.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillFile {
    pub scope: SkillScope,
    /// The folder name (the skill's identity).
    pub name: String,
    /// The `SKILL.md` path.
    pub path: String,
    pub frontmatter: Value,
    pub body: String,
    pub raw: String,
    /// The folder name fails the engine's offerable-name rule.
    pub not_offered: bool,
}

impl SkillFile {
    /// Reads one file of the reply; `None` when its `scope` isn't one of
    /// the two (the route never sends that).
    pub fn from_json(v: &Value) -> Option<SkillFile> {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        Some(SkillFile {
            scope: SkillScope::parse(v["scope"].as_str()?)?,
            name: s("name"),
            path: s("path"),
            frontmatter: v.get("frontmatter").cloned().unwrap_or(Value::Null),
            body: s("body"),
            raw: s("raw"),
            not_offered: v["notOffered"].as_bool().unwrap_or(false),
        })
    }

    /// `fm.description` (page.tsx:248): what the row shows under the name,
    /// when truthy (a number shows as its text).
    pub fn description(&self) -> Option<String> {
        let d = self.frontmatter.get("description")?;
        match d {
            Value::String(_) | Value::Number(_) if js::truthy(d) => Some(js::to_string(Some(d))),
            _ => None,
        }
    }

    /// `Array.isArray(fm["allowed-tools"]) ? fm["allowed-tools"] : []`
    /// (page.tsx:249), each item as React prints it (`null` prints
    /// nothing).
    pub fn tools(&self) -> Vec<String> {
        match self.frontmatter.get("allowed-tools") {
            Some(Value::Array(items)) => items
                .iter()
                .map(|t| match t {
                    Value::Null | Value::Bool(_) => String::new(),
                    t => js::to_string(Some(t)),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The `SKILL.md` name the row shows beside the folder name: none for
    /// a not-offered skill (page.tsx:283: "a not-offered skill can't be
    /// found by either name").
    pub fn shown_md_name(&self) -> Option<String> {
        if self.not_offered {
            None
        } else {
            skill_md_name(&self.frontmatter, &self.name)
        }
    }

    /// `ignoredSkillMdName(f.frontmatter)`.
    pub fn ignored_md_name(&self) -> Option<String> {
        ignored_skill_md_name(&self.frontmatter)
    }

    /// Whether the row stays under the search `q` (already trimmed and
    /// lower-cased): `` `${f.name} ${mdName} ${fm.description ?? ""}
    /// ${tools.join(" ")}`.toLowerCase().includes(q) `` (page.tsx:246-251).
    /// The search's `mdName` is `skillMdName` even for a not-offered skill.
    pub fn matches(&self, q: &str) -> bool {
        let md = skill_md_name(&self.frontmatter, &self.name).unwrap_or_default();
        let description = match self.frontmatter.get("description") {
            None | Some(Value::Null) => String::new(),
            d => js::to_string(d),
        };
        let tools = match self.frontmatter.get("allowed-tools") {
            Some(Value::Array(items)) => items
                .iter()
                .map(|t| match t {
                    Value::Null => String::new(),
                    t => js::to_string(Some(t)),
                })
                .collect::<Vec<_>>()
                .join(" "),
            _ => String::new(),
        };
        format!("{} {md} {description} {tools}", self.name)
            .to_lowercase()
            .contains(q)
    }
}

/// One scope's listing: `{ scope, files }`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeFiles {
    pub scope: SkillScope,
    pub files: Vec<SkillFile>,
}

/// The reply's `scopes`: each entry whose scope is known (the route sends
/// `user` then `project`). `Err` is what iterating a non-array throws.
pub fn scopes_from_json(d: &Value) -> Result<Vec<ScopeFiles>, String> {
    if d.is_null() {
        return Err("Cannot read properties of null (reading 'scopes')".into());
    }
    let Some(scopes) = d.get("scopes").and_then(Value::as_array) else {
        return Err("d.scopes is not iterable".into());
    };
    Ok(scopes
        .iter()
        .filter_map(|s| {
            Some(ScopeFiles {
                scope: SkillScope::parse(s["scope"].as_str()?)?,
                files: s["files"]
                    .as_array()
                    .map(|fs| fs.iter().filter_map(SkillFile::from_json).collect())
                    .unwrap_or_default(),
            })
        })
        .collect())
}

/// The not-offered badge's text (page.tsx:35).
pub const NOT_OFFERED_BADGE: &str = "Not offered to Claude until renamed";

/// `NOT_OFFERED_TITLE` (page.tsx:26): the badge's tooltip.
pub fn not_offered_title() -> String {
    format!(
        "Claude Code won't offer this skill until its folder is renamed: {}.",
        skill_names::ENGINE_NAME_RULE_MESSAGE
    )
}

/// `IgnoredMdName`'s tooltip (page.tsx:53).
pub fn ignored_name_title() -> String {
    format!(
        "Claude Code ignores this SKILL.md name and uses the folder name: {}",
        skill_names::ENGINE_NAME_RULE_MESSAGE
    )
}

/// The `SKILL.md` name's tooltip (page.tsx:292, :444).
pub const MD_NAME_TITLE: &str = "Name in SKILL.md \u{2014} Claude finds the skill by either name";

/// The empty editor pane (page.tsx:345).
pub const PICK_A_SKILL: &str = "Pick a skill on the left, or create a new one.";

/// `prompt()`'s message (page.tsx:181) and default.
pub const CREATE_PROMPT: &str = "New skill name (directory name, no spaces):";
pub const CREATE_DEFAULT: &str = "my-skill";

/// `alert()` on a refused name (page.tsx:184).
pub const CREATE_NAME_RULE: &str = "Name must be alphanumeric, dots, dashes, underscores.";

/// `TEMPLATE` (page.tsx:61): a new skill's `SKILL.md`.
pub const TEMPLATE: &str = "---
name: my-skill
description: One-line description of when this skill applies. Be specific \u{2014} Claude reads this to decide when to invoke it.
allowed-tools:
  - Read
  - Grep
  - Glob
  - Bash
---

# My skill

What this skill does, when to invoke it, and the steps to follow. Keep it
short and opinionated \u{2014} long skill docs get skipped.
";

/// `TEMPLATE.replace("name: my-skill", `name: ${name}`)` (page.tsx:195):
/// the first occurrence only. The name passed the create rule, so it holds
/// no `$` replacement pattern.
pub fn template_for(name: &str) -> String {
    TEMPLATE.replacen("name: my-skill", &format!("name: {name}"), 1)
}

/// `/^[\w.\-]+$/.test(name)` (page.tsx:183): the create prompt's rule,
/// ASCII letters, digits, `_`, `.` and `-` (no `u` flag, so `\w` is ASCII).
pub fn is_creatable_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// The delete `confirm()` (page.tsx:164): the name with its hidden
/// characters as tokens.
pub fn delete_message(scope: SkillScope, name: &str) -> String {
    let (shown, _) = skill_names::visualize_hidden_name_unicode(name);
    format!(
        "Delete skill \"{shown}\" and its directory from {}?",
        scope.label()
    )
}

/// `visualizeHiddenNameUnicode(name).visualized`: the folder name as the
/// row and the editor show it.
pub fn visualized(name: &str) -> String {
    skill_names::visualize_hidden_name_unicode(name).0
}

/// `frontmatterNameShown(raw)` (skill-names.ts:91): the engine's base rule
/// on the name with `&lt;` / `&gt;` folded back to `<`.
fn frontmatter_name_shown(raw: &str) -> bool {
    skill_names::is_engine_shown_name(&raw.replace("&lt;", "<").replace("&gt;", "<"))
}

/// `skillMdName(frontmatter, folderName)` (skill-names.ts:110): the
/// `SKILL.md` `name` when it is a non-empty string (trimmed) that differs
/// from the folder name after NFC, and the engine shows it.
pub fn skill_md_name(frontmatter: &Value, folder_name: &str) -> Option<String> {
    let raw = frontmatter.get("name")?.as_str()?;
    let name = js::trim(raw);
    if name.is_empty() || name.nfc().eq(folder_name.nfc()) {
        return None;
    }
    if !frontmatter_name_shown(raw) {
        return None;
    }
    Some(name.to_owned())
}

/// `ignoredSkillMdName(frontmatter)` (skill-names.ts:128): the `SKILL.md`
/// `name` the engine ignores, as written.
pub fn ignored_skill_md_name(frontmatter: &Value) -> Option<String> {
    let raw = frontmatter.get("name")?.as_str()?;
    if js::trim(raw).is_empty() || frontmatter_name_shown(raw) {
        return None;
    }
    Some(raw.to_owned())
}

/// `IgnoredMdName`'s shown text (page.tsx:45): the hidden characters as
/// tokens, then every edge run of spaces and every run of two or more as
/// `‹U+0020›` each (`.replace(/^ +| +$| {2,}/g, …)`).
pub fn ignored_name_shown(name: &str) -> String {
    let (v, _) = skill_names::visualize_hidden_name_unicode(name);
    let chars: Vec<char> = v.chars().collect();
    let mut out = String::with_capacity(v.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != ' ' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i] == ' ' {
            i += 1;
        }
        let run = i - start;
        if start == 0 || i == chars.len() || run >= 2 {
            out.push_str(&"\u{2039}U+0020\u{203A}".repeat(run));
        } else {
            out.push(' ');
        }
    }
    out
}
