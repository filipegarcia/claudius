//! The JSON the Memory page reads (`ScopeFile` / `ResolvedHierarchy` of
//! `lib/client/useClaudeMd.ts`, `AutoMemoryFile` / `RuleFile` of
//! `useAutoMemory.ts` / `useRules.ts`), the labels and texts it shows, and
//! the page-local helpers it runs: `slugFromName` (page.tsx:403),
//! `parseFrontmatter` (page.tsx:558), `fmtModified` (page.tsx:581), the
//! rows' size label (page.tsx:351) and the Resolved button's
//! `toLocaleString()` (page.tsx:155).

use chrono::{Datelike as _, TimeZone};
use claudius_agent::js;
use claudius_core::{js_date, js_string};
use serde_json::Value;

pub use claudius_core::claudemd::{
    ClaudeMdScope as Scope, MEMORY_READONLY_FOLDER_NOTICE, MEMORY_READONLY_NOTICE,
};

/// `—`, the page's "no value".
pub const DASH: &str = "\u{2014}";

/// The header's `ScopeToggle` (components/nav/ScopeToggle.tsx:6),
/// `useState<IaScope>("workspace")` (page.tsx:26).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IaScope {
    #[default]
    Workspace,
    Account,
}

impl IaScope {
    /// The toggle's labels (`workspaceLabel` / `accountLabel` defaults).
    pub fn label(self) -> &'static str {
        match self {
            IaScope::Workspace => "Workspace",
            IaScope::Account => "Account",
        }
    }

    /// ClaudeMdSection's tabs (page.tsx:81): `account` the user CLAUDE.md
    /// only, `workspace` the three project ones, in `SCOPE_ORDER`.
    pub fn claude_md_scopes(self) -> &'static [Scope] {
        match self {
            IaScope::Account => &[Scope::User],
            IaScope::Workspace => &[Scope::Project, Scope::ProjectClaude, Scope::Local],
        }
    }

    /// The tab open when the section mounts (page.tsx:83).
    pub fn first_claude_md_scope(self) -> Scope {
        match self {
            IaScope::Account => Scope::User,
            IaScope::Workspace => Scope::Project,
        }
    }

    /// The rules' scope (page.tsx:752): `account` the user's.
    pub fn rule_scope(self) -> RuleScope {
        match self {
            IaScope::Account => RuleScope::User,
            IaScope::Workspace => RuleScope::Project,
        }
    }
}

/// `SCOPE_META[scope].label` (page.tsx:15).
pub fn scope_label(s: Scope) -> &'static str {
    match s {
        Scope::User => "User",
        Scope::Project => "Project",
        Scope::ProjectClaude => "Project (.claude)",
        Scope::Local => "Local",
    }
}

/// `SCOPE_META[scope].hint` (page.tsx:15): the tab's tooltip.
pub fn scope_hint(s: Scope) -> &'static str {
    match s {
        Scope::User => "~/.claude/CLAUDE.md",
        Scope::Project => "<cwd>/CLAUDE.md (falls back to AGENTS.md if absent)",
        Scope::ProjectClaude => "<cwd>/.claude/CLAUDE.md",
        Scope::Local => "<cwd>/CLAUDE.local.md (gitignored)",
    }
}

/// `RuleScope` (useRules.ts:9).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuleScope {
    User,
    Project,
}

impl RuleScope {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleScope::User => "user",
            RuleScope::Project => "project",
        }
    }

    /// The section's title (page.tsx:778).
    pub fn title(self) -> &'static str {
        match self {
            RuleScope::User => "User rules",
            RuleScope::Project => "Project rules",
        }
    }
}

/// `CLAUDE_CONFIG_DIR` starting with `~`, which isn't expanded (CC 2.1.352).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigDirTilde {
    pub value: String,
    pub suggested: Option<String>,
}

/// A `ScopeFile` (useClaudeMd.ts:7) as the page reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeFile {
    pub scope: Scope,
    /// `path ?? "—"` shows the dash when absent.
    pub path: Option<String>,
    /// Truthy `exists`.
    pub exists: bool,
    /// `content ?? ""`.
    pub content: String,
    /// `writable === false` (page.tsx:184): only a real `false` warns.
    pub read_only: bool,
    /// Truthy `usingAgentsFallback`.
    pub using_agents_fallback: bool,
    /// `~`-abbreviated path, "user" scope only (CC 2.1.334).
    pub display_path: Option<String>,
    /// `~/.claude` instruction files ignored because `CLAUDE_CONFIG_DIR` points
    /// elsewhere (CC 2.1.349).
    pub stranded_defaults: Vec<String>,
    /// With `stranded_defaults`: the `~`-relative config folder in use (CC 2.1.349).
    pub config_dir_display: Option<String>,
    /// Set when `CLAUDE_CONFIG_DIR` starts with `~` (CC 2.1.352).
    pub config_dir_tilde: Option<ConfigDirTilde>,
    /// `Some(false)` when the file opens read-only (encoding or `~` config dir).
    pub editable: Option<bool>,
    /// Why the file opened read-only when `editable == Some(false)`.
    pub read_only_reason: Option<String>,
    /// Encoding label for the fallback read-only notice when `read_only_reason`
    /// is absent.
    pub encoding_label: Option<String>,
}

impl ScopeFile {
    /// One entry of the reply's `scopes`; `None` for an unknown scope (the
    /// page's `find`s never match it).
    pub fn from_json(v: &Value) -> Option<ScopeFile> {
        let stranded_defaults = v
            .get("strandedDefaults")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let config_dir_tilde = v
            .get("configDirTilde")
            .and_then(Value::as_object)
            .and_then(|o| {
                let value = o.get("value")?.as_str()?.to_owned();
                let suggested = o
                    .get("suggested")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                Some(ConfigDirTilde { value, suggested })
            });
        Some(ScopeFile {
            scope: Scope::parse(v.get("scope")?.as_str()?)?,
            path: v.get("path").and_then(Value::as_str).map(str::to_owned),
            exists: v.get("exists").is_some_and(js::truthy),
            content: v
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            read_only: matches!(v.get("writable"), Some(Value::Bool(false))),
            using_agents_fallback: v.get("usingAgentsFallback").is_some_and(js::truthy),
            display_path: v
                .get("displayPath")
                .and_then(Value::as_str)
                .map(str::to_owned),
            stranded_defaults,
            config_dir_display: v
                .get("configDirDisplay")
                .and_then(Value::as_str)
                .map(str::to_owned),
            config_dir_tilde,
            editable: v.get("editable").and_then(Value::as_bool),
            read_only_reason: v
                .get("readOnlyReason")
                .and_then(Value::as_str)
                .map(str::to_owned),
            encoding_label: v
                .get("encodingLabel")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }

    /// `displayPath ?? path` (CC 2.1.334).
    pub fn shown_path(&self) -> Option<&str> {
        self.display_path.as_deref().or(self.path.as_deref())
    }

    /// Whether the editor is locked read-only (encoding or `~` `CLAUDE_CONFIG_DIR`).
    pub fn is_locked(&self) -> bool {
        self.editable == Some(false)
            || (self.scope == Scope::User && self.config_dir_tilde.is_some())
    }

    /// The config folder label for the stranded-defaults notice (CC 2.1.349).
    pub fn config_dir_label(&self) -> Option<String> {
        self.config_dir_display.clone().or_else(|| {
            self.display_path
                .as_deref()
                .and_then(|p| p.strip_suffix("/CLAUDE.md"))
                .map(str::to_owned)
        })
    }
}

/// A `ResolvedSegment` (useClaudeMd.ts:18).
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub source: String,
    pub content: String,
    pub depth: f64,
}

/// One scope of the `ResolvedHierarchy` (useClaudeMd.ts:25).
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedScope {
    pub scope: Scope,
    pub path: String,
    pub exists: bool,
    pub segments: Vec<Segment>,
}

/// The `ResolvedHierarchy` (`GET /api/claudemd?…&resolved=1`).
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub scopes: Vec<ResolvedScope>,
    pub total_chars: f64,
}

impl Resolved {
    pub fn from_json(v: &Value) -> Resolved {
        let s = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let scopes = v
            .get("scopes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        Some(ResolvedScope {
                            scope: Scope::parse(r.get("scope")?.as_str()?)?,
                            path: s(r, "path"),
                            exists: r.get("exists").is_some_and(js::truthy),
                            segments: r
                                .get("segments")
                                .and_then(Value::as_array)
                                .map(|segs| {
                                    segs.iter()
                                        .map(|g| Segment {
                                            source: s(g, "source"),
                                            content: s(g, "content"),
                                            depth: g
                                                .get("depth")
                                                .and_then(Value::as_f64)
                                                .unwrap_or(0.0),
                                        })
                                        .collect()
                                })
                                .unwrap_or_default(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Resolved {
            scopes,
            total_chars: v.get("totalChars").and_then(Value::as_f64).unwrap_or(0.0),
        }
    }
}

/// What `GET /api/claudemd` and its `&resolved=1` twin answer together
/// (useClaudeMd.ts:46-61): the scopes, and the hierarchy when that read
/// was ok (a failed one keeps the previous).
#[derive(Clone, Debug, PartialEq)]
pub struct ClaudeMdRead {
    pub scopes: Vec<ScopeFile>,
    pub resolved: Option<Resolved>,
}

/// An `AutoMemoryFile` / `RuleFile` (`{ name, path, size, modifiedMs }`).
#[derive(Clone, Debug, PartialEq)]
pub struct MdFile {
    pub name: String,
    pub path: String,
    pub size: f64,
    pub modified_ms: f64,
    /// A linked rule Claude Code doesn't load (GF1086).
    pub not_loaded: bool,
}

impl MdFile {
    pub fn from_json(v: &Value) -> MdFile {
        MdFile {
            name: v
                .get("name")
                .map(|n| js::to_string(Some(n)))
                .unwrap_or_default(),
            path: v
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            size: v.get("size").and_then(Value::as_f64).unwrap_or(f64::NAN),
            modified_ms: v.get("modifiedMs").and_then(Value::as_f64).unwrap_or(0.0),
            not_loaded: v.get("notLoaded") == Some(&Value::Bool(true)),
        }
    }

    /// The row's `{Math.round(f.size / 100) / 10}K` (page.tsx:351, :830).
    pub fn size_label(&self) -> String {
        let size = size_label(self.size);
        if self.not_loaded {
            return format!("{size} \u{b7} outside the project, not loaded");
        }
        size
    }
}

/// A list's `{ dir, files }`.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    /// `dir ?? "—"` shows the dash when absent.
    pub dir: Option<String>,
    pub files: Vec<MdFile>,
}

impl Listing {
    pub fn from_json(v: &Value) -> Listing {
        Listing {
            dir: v.get("dir").and_then(Value::as_str).map(str::to_owned),
            files: v
                .get("files")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(MdFile::from_json).collect())
                .unwrap_or_default(),
        }
    }
}

/// `MemoryType` (page.tsx:401).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MemoryType {
    #[default]
    User,
    Feedback,
    Project,
    Reference,
}

impl MemoryType {
    /// The `<select>`'s options, in order (page.tsx:483).
    pub const ALL: [MemoryType; 4] = [
        MemoryType::User,
        MemoryType::Feedback,
        MemoryType::Project,
        MemoryType::Reference,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            MemoryType::User => "user",
            MemoryType::Feedback => "feedback",
            MemoryType::Project => "project",
            MemoryType::Reference => "reference",
        }
    }

    pub fn parse(s: &str) -> Option<MemoryType> {
        MemoryType::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// `TYPE_HINTS[type]` (page.tsx:411): the create body's placeholder.
    pub fn hint(self) -> &'static str {
        match self {
            MemoryType::User => "Information about the user \u{2014} role, knowledge, preferences.",
            MemoryType::Feedback => {
                "Guidance about how to approach work. Use **Why:** + **How to apply:** lines."
            }
            MemoryType::Project => {
                "Project-specific facts, in-flight work, deadlines. Use **Why:** + **How to apply:** lines."
            }
            MemoryType::Reference => "Pointer to where information lives in external systems.",
        }
    }
}

/// `slugFromName(name)` (page.tsx:403): lower-cased, each run of anything
/// but `a-z0-9` as one `_`, the edge `_`s trimmed; `memory` when nothing
/// is left.
pub fn slug_from_name(name: &str) -> String {
    let lower = js_string::to_lower(name);
    let mut out = String::with_capacity(lower.len());
    let mut in_run = false;
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    let cleaned = out.trim_matches('_');
    if cleaned.is_empty() {
        "memory".into()
    } else {
        cleaned.to_owned()
    }
}

/// CreateMemoryForm's derived filename (page.tsx:449):
/// `` `${type}_${slugFromName(name)}.md` ``.
pub fn derived_filename(t: MemoryType, name: &str) -> String {
    format!("{}_{}.md", t.as_str(), slug_from_name(name))
}

/// `/^[\w.\-]+\.md$/.test(filename)` (page.tsx:453, :889).
pub fn is_valid_filename(name: &str) -> bool {
    claudius_core::auto_memory::is_valid_memory_filename(name)
}

/// `MEMORY.md`, the index: shown as plain text, bold in the list
/// (page.tsx:346, :365).
pub const MEMORY_INDEX: &str = "MEMORY.md";

/// A parsed memory file (page.tsx:560).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub name: String,
    pub description: String,
    pub type_: MemoryType,
    pub body: String,
    /// `""` when the file has no `modified` line.
    pub modified: String,
}

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `` fm.match(new RegExp(`^${k}:\\s*(.*)$`, "m"))?.[1].trim() ?? "" ``
/// (page.tsx:564): on the first line starting `k:`, after the whitespace
/// that follows (it can run over line ends), the text to the next line
/// terminator, trimmed.
fn front_matter_get(fm: &str, key: &str) -> String {
    let starts = std::iter::once(0).chain(
        fm.char_indices()
            .filter(|(_, c)| is_line_terminator(*c))
            .map(|(i, c)| i + c.len_utf8()),
    );
    for start in starts {
        let Some(rest) = fm[start..]
            .strip_prefix(key)
            .and_then(|r| r.strip_prefix(':'))
        else {
            continue;
        };
        let rest = rest.trim_start_matches(js::is_whitespace);
        let end = rest.find(is_line_terminator).unwrap_or(rest.len());
        return js::trim(&rest[..end]).to_owned();
    }
    String::new()
}

/// `parseFrontmatter(raw)` (page.tsx:558): `/^---\n([\s\S]*?)\n---\n?\n?([\s\S]*)$/`,
/// `None` without that block or without a `name`; a `type` that isn't one
/// of the four reads as `user`. Unlike the server's parser, quoted values
/// stay quoted.
pub fn parse_frontmatter(raw: &str) -> Option<Parsed> {
    let rest = raw.strip_prefix("---\n")?;
    let close = rest.find("\n---")?;
    let fm = &rest[..close];
    let mut body = &rest[close + 4..];
    for _ in 0..2 {
        body = body.strip_prefix('\n').unwrap_or(body);
    }
    let name = front_matter_get(fm, "name");
    if name.is_empty() {
        return None;
    }
    // Claude Code nests it under `metadata:`; the web page shows "user".
    let t = match front_matter_get(fm, "type") {
        t if t.is_empty() => claudius_core::auto_memory::nested_metadata(fm, "type"),
        t => Some(t),
    }
    .unwrap_or_default();
    let type_ = if t.is_empty() {
        MemoryType::User
    } else {
        MemoryType::parse(&t).unwrap_or(MemoryType::User)
    };
    Some(Parsed {
        name,
        description: front_matter_get(fm, "description"),
        type_,
        body: body.to_owned(),
        modified: front_matter_get(fm, "modified"),
    })
}

/// `Math.round(x)` for the non-negative sizes: ties up.
fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// `` `${Math.round(size / 100) / 10}K` `` (page.tsx:351).
pub fn size_label(size: f64) -> String {
    format!("{}K", js::number_to_string(js_round(size / 100.0) / 10.0))
}

/// `n.toLocaleString()` in en-US for the Resolved button's count: groups
/// of three with `,` (the count is a whole number; anything else is
/// written as `String(n)`).
pub fn locale_int(n: f64) -> String {
    if !n.is_finite() || n.fract() != 0.0 || n.abs() >= 1e21 {
        return js::number_to_string(n);
    }
    let digits = format!("{}", n.abs() as u128);
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0.0 { format!("-{out}") } else { out }
}

/// The Resolved / Editor toggle's label (page.tsx:155).
pub fn resolved_label(show_resolved: bool, total_chars: f64) -> String {
    if show_resolved {
        "Editor".into()
    } else {
        format!("Resolved ({} chars)", locale_int(total_chars))
    }
}

/// What `fmtModified` is given: the list's `modifiedMs` or the
/// frontmatter's `modified` text.
#[derive(Clone, Copy, Debug)]
pub enum Stamp<'a> {
    Ms(f64),
    Text(&'a str),
}

/// `fmtModified(input)` (page.tsx:581) at `now_ms`: `—` for none (`0`,
/// NaN, `""`) or an unreadable date, `just now`, `5m ago`, `3h ago`,
/// `2d ago`, then the en-US local date (`12/6/2026`).
pub fn fmt_modified<Tz: TimeZone>(tz: &Tz, input: Stamp<'_>, now_ms: f64) -> String {
    let ms = match input {
        Stamp::Ms(ms) if ms == 0.0 || ms.is_nan() => return DASH.into(),
        Stamp::Ms(ms) => ms,
        Stamp::Text("") => return DASH.into(),
        Stamp::Text(t) => match js_date::date_parse(t) {
            Some(ms) => ms as f64,
            None => return DASH.into(),
        },
    };
    if !ms.is_finite() {
        return DASH.into();
    }
    let diff = (now_ms - ms).max(0.0);
    if diff < 60_000.0 {
        "just now".into()
    } else if diff < 3_600_000.0 {
        format!("{}m ago", (diff / 60_000.0).floor())
    } else if diff < 86_400_000.0 {
        format!("{}h ago", (diff / 3_600_000.0).floor())
    } else if diff < 30.0 * 86_400_000.0 {
        format!("{}d ago", (diff / 86_400_000.0).floor())
    } else {
        locale_date(tz, ms)
    }
}

/// `new Date(ms).toLocaleDateString()` in en-US: `11/26/2026`.
pub fn locale_date<Tz: TimeZone>(tz: &Tz, ms: f64) -> String {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return "Invalid Date".into();
    }
    match tz.timestamp_millis_opt(ms as i64).single() {
        Some(d) => format!("{}/{}/{}", d.month(), d.day(), d.year()),
        None => "Invalid Date".into(),
    }
}

/// `Date.now()`.
pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// `query.trim().toLowerCase()` and the lists' `f.name.toLowerCase()
/// .includes(q)` (page.tsx:259, :757).
pub fn name_matches(name: &str, q: &str) -> bool {
    js_string::to_lower(name).contains(q)
}

// ---- texts -------------------------------------------------------------------

/// The header search's placeholder (page.tsx:51).
pub const SEARCH_PLACEHOLDER: &str = "Search memory files";
/// The CLAUDE.md textarea's placeholder (page.tsx:215).
pub const EDITOR_PLACEHOLDER: &str = "(empty \u{2014} start typing to create the file)";
/// The AGENTS.md badge (page.tsx:177) and its tooltip (page.tsx:175).
pub const AGENTS_BADGE: &str = "reading AGENTS.md (no CLAUDE.md)";
pub const AGENTS_TITLE: &str = "No CLAUDE.md in this project \u{2014} Claude Code reads AGENTS.md instead, so this editor shows AGENTS.md too.";
/// AutoMemorySection on the account side (page.tsx:287).
pub const AUTO_ACCOUNT_LEAD: &str = "Auto-memory is per-workspace. Switch the scope to ";
pub const AUTO_ACCOUNT_TAIL: &str = " to view it.";
/// The unparseable memory file's notice (page.tsx:619).
pub const UNPARSEABLE: &str =
    "Couldn't parse frontmatter. Showing raw contents \u{2014} edit via the file directly.";
/// The rule filename's hint (page.tsx:924).
pub const RULE_FILENAME_HINT_LEAD: &str = "Must match ";
pub const RULE_FILENAME_PATTERN: &str = "/^[\\w.\\-]+\\.md$/";
pub const RULE_FILENAME_HINT_TAIL: &str = " \u{2014} a bare *.md filename.";
/// The name field's tooltip in the edit form (page.tsx:669).
pub const NAME_LOCKED_TITLE: &str = "Identity is locked. Rename via delete + create.";

/// The delete `confirm()` (page.tsx:386, :859).
pub fn delete_message(name: &str) -> String {
    format!("Delete {name}? This cannot be undone.")
}

/// The `localStorage` key for the one-time `CLAUDE_CONFIG_DIR` notice
/// (`lib/client/useConfigDirNotice.ts`).
pub const CONFIG_DIR_NOTICE_STORAGE_KEY: &str = "claudius.memory.configDirNoticeDismissed";

/// The tooltip on the stranded-defaults notice's dismiss button (CC 2.1.349).
pub const DISMISS_CONFIG_DIR_TITLE: &str = "Don't show this again for this config folder";

/// The stale-save conflict copy (`lib/server/auto-memory.ts`, CC 2.1.347).
pub const STALE_MEMORY_ERROR: &str = "This memory changed on disk since you opened it. Reload to get the latest (your unsaved edits will be discarded).";

/// The confirm-before-Reload prompt when the edit form is dirty (CC 2.1.347).
pub const RELOAD_CONFIRM_MESSAGE: &str = "Discard your edits and load the version on disk?";

/// Why the user `CLAUDE.md` opens read-only under a `~` `CLAUDE_CONFIG_DIR`
/// (`lib/server/claudemd.ts`, CC 2.1.352).
pub const TILDE_READ_ONLY_REASON: &str = "Read-only: CLAUDE_CONFIG_DIR starts with ~, so this isn't the file Claude Code loads. Set it to a full path and restart Claudius to edit it here.";

/// Copy for the `CLAUDE_CONFIG_DIR` stranded-defaults notice (CC 2.1.349).
pub fn stranded_notice_text(stranded: &[String], config_dir_label: &str) -> String {
    let paths = stranded.join(" and ");
    let verb = if stranded.len() > 1 {
        "aren't"
    } else {
        "isn't"
    };
    let pronoun = if stranded.len() > 1 { "them" } else { "it" };
    format!(
        "{paths} {verb} loaded any more: CLAUDE_CONFIG_DIR points Claude Code at {config_dir_label}, so it reads user instructions from there. Move or link {pronoun} into that folder to keep using {pronoun}."
    )
}

/// Copy for the `~` `CLAUDE_CONFIG_DIR` notice (CC 2.1.352).
pub fn tilde_notice_text(tilde: &ConfigDirTilde) -> String {
    let suggested = tilde
        .suggested
        .as_deref()
        .map(|s| format!(", such as {s}"))
        .unwrap_or_default();
    format!(
        "CLAUDE_CONFIG_DIR is {}, and the ~ isn't expanded: Claude Code reads a {} folder inside each project instead of your home folder, so every project gets its own settings and instructions, and this file isn't the one it loads. Set it to a full path{suggested}, then restart Claudius.",
        tilde.value, tilde.value
    )
}
