//! The shapes the Git routes answer (`lib/server/git.ts`, `pr-badge.ts`,
//! `workspaces-store.ts`), as the page reads them, and the few JS string
//! rules the page's helpers lean on (UTF-16 lengths and slices, `trim`,
//! `String(number)`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `GitFileChange`: one porcelain entry. `index` / `worktree` are the
/// one-letter `GitStatusCode`s (`" "`, `M`, `A`, `D`, `R`, `C`, `T`, `U`,
/// `?`, `!`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileChange {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub index: String,
    pub worktree: String,
    #[serde(default)]
    pub untracked: bool,
}

impl GitFileChange {
    /// A tracked change (`index` + `worktree` codes).
    pub fn new(path: &str, index: &str, worktree: &str) -> Self {
        GitFileChange {
            path: path.into(),
            old_path: None,
            index: index.into(),
            worktree: worktree.into(),
            untracked: false,
        }
    }

    /// An untracked file (`??`).
    pub fn untracked(path: &str) -> Self {
        GitFileChange {
            path: path.into(),
            old_path: None,
            index: "?".into(),
            worktree: "?".into(),
            untracked: true,
        }
    }
}

/// `GitStatusPayload` (`useGitStatus.ts`): `GET git/status`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusPayload {
    pub is_repo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<f64>,
    /// Not TS (GF729): the merge, rebase, … still open in the work tree, as
    /// its git command ([`Self::open_operation`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(flatten)]
    pub more: StatusMore,
    #[serde(default)]
    pub files: Vec<GitFileChange>,
}

/// What else only the Rust server says about the work tree; each is left out
/// when there is nothing to say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StatusMore {
    /// The workspace's folder under the repository's top, with a `/` at its
    /// end (GF696): `files` count from the top.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// The listed paths that are submodules (GF712).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub submodules: Vec<String>,
    /// Where Push goes, when there is more than one remote (GF697).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_remote: Option<String>,
    /// The signing program a commit waits for (GF998).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signing: Option<String>,
}

impl StatusMore {
    /// `path` (from the top) as seen from the workspace's folder, `../` for
    /// each folder it has to leave.
    pub fn from_workspace(&self, path: &str) -> String {
        let here: Vec<&str> = self.prefix.split('/').filter(|p| !p.is_empty()).collect();
        let parts: Vec<&str> = path.split('/').collect();
        let same = here
            .iter()
            .zip(&parts[..parts.len() - 1])
            .take_while(|(a, b)| a == b)
            .count();
        format!(
            "{}{}",
            "../".repeat(here.len() - same),
            parts[same..].join("/")
        )
    }

    /// [`Self::from_workspace`] of a path inside the workspace's folder.
    pub fn inside_workspace<'a>(&self, path: &'a str) -> Option<&'a str> {
        path.strip_prefix(self.prefix.as_str())
    }
}

impl GitStatusPayload {
    /// `operation`, when it is one that takes `--continue` and `--abort`.
    pub fn open_operation(&self) -> Option<&'static str> {
        let op = self.operation.as_deref()?;
        ["merge", "rebase", "cherry-pick", "revert", "am"]
            .into_iter()
            .find(|known| *known == op)
    }
}

/// `BranchInfo` (`BranchSwitcher.tsx`): one row of `GET git/branches`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchInfo {
    pub name: String,
    /// `"local"` or `"remote"`.
    pub kind: String,
    pub sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(default)]
    pub committer_date: String,
    #[serde(default)]
    pub current: bool,
}

impl BranchInfo {
    pub fn is_local(&self) -> bool {
        self.kind == "local"
    }
    pub fn is_remote(&self) -> bool {
        self.kind == "remote"
    }
}

/// `PrBadge` (`lib/shared/pr-badge.ts`): `GET git/pr-status`'s `badge`.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct PrBadge {
    /// `"github"` or `"gitlab"`.
    pub host: String,
    pub number: f64,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `open` / `draft` / `merged` / `closed`.
    pub state: String,
    /// `passing` / `failing` / `pending` / `none`.
    pub checks: String,
}

/// `BaseDivergence` (`lib/shared/base-divergence.ts`, CC 2.1.348):
/// `GET git/pr-status`'s `base` — how far the current branch is behind its
/// base (the PR's base branch, else the remote's default) and whether its open
/// PR has new commits to pull.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseDivergence {
    /// Base branch name, e.g. `"main"`.
    #[serde(default)]
    pub base: String,
    /// The ref the counts were taken against, e.g. `"origin/main"`.
    #[serde(default)]
    pub base_ref: String,
    /// Commits on the base that this branch doesn't have.
    #[serde(default)]
    pub behind: f64,
    /// Commits on this branch that the base doesn't have.
    #[serde(default)]
    pub ahead: f64,
    /// The PR's head has commits this branch doesn't.
    #[serde(default)]
    pub pr_has_new_commits: bool,
}

/// `GET git/pr-status` response: `{ badge, base }`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct PrStatusPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<PrBadge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<BaseDivergence>,
    /// Not TS (GF1050): the pull request couldn't be looked up, so `base`
    /// isn't known.
    #[serde(default)]
    pub failed: bool,
    /// The comparison with the default branch, when `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_base: Option<BaseDivergence>,
}

/// `{ diff, binary }`: `GET git/diff`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct DiffPayload {
    #[serde(default)]
    pub diff: String,
    #[serde(default)]
    pub binary: bool,
}

/// `POST git/commit`'s `{ sha, subject }`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct CommitOk {
    #[serde(default)]
    pub sha: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
}

/// `CommitPrefixConfig` (`lib/shared/commit-prefix.ts`): a workspace's
/// `commitPrefix`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitPrefixConfig {
    pub enabled: bool,
    pub branch_pattern: String,
    pub template: String,
}

impl CommitPrefixConfig {
    /// A workspace's `commitPrefix` as the store holds it: `None` unless it
    /// is an object with string `branchPattern` / `template` (the page
    /// would throw at `.trim()` on anything else); `enabled` is JS truthy.
    pub fn from_value(v: &Value) -> Option<CommitPrefixConfig> {
        let o = v.as_object()?;
        let enabled = o.get("enabled").is_some_and(truthy);
        let branch_pattern = o.get("branchPattern")?.as_str()?.to_owned();
        let template = o.get("template")?.as_str()?.to_owned();
        Some(CommitPrefixConfig {
            enabled,
            branch_pattern,
            template,
        })
    }
}

/// JS truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0. && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

// ---- JS string rules ------------------------------------------------------

/// JS whitespace (`\s`, what `trim` strips): Unicode `White_Space` minus
/// U+0085, plus U+FEFF.
pub fn is_js_whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `String.prototype.trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// `String.prototype.trimEnd`.
pub fn js_trim_end(s: &str) -> &str {
    s.trim_end_matches(is_js_whitespace)
}

/// `s.length` (UTF-16 code units).
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` on UTF-16 units (a split surrogate pair becomes U+FFFD,
/// as the lone half would print).
pub fn js_slice_to(s: &str, n: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// `String(n)` for the numbers the page prints (counts, line numbers, PR
/// numbers): integers below 1e21 in full, larger ones with an exponent.
pub fn js_number(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0. { "Infinity" } else { "-Infinity" }.into();
    }
    if n == 0. {
        return "0".into();
    }
    if n.abs() >= 1e21 {
        let s = format!("{n:e}");
        return match s.split_once('e') {
            Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
            _ => s,
        };
    }
    format!("{n}")
}

/// The `s` suffix of the page's counts (`file{n === 1 ? "" : "s"}`).
pub fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// `FilePayload` (FileEditor.tsx:8): `GET files?path=&base=git`, as the
/// editor reads it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePayload {
    #[serde(default)]
    pub rel_path: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub size_bytes: f64,
    #[serde(default)]
    pub modified_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<bool>,
}

/// `POST shell`'s answer (page.tsx:982), as the page reads it: `stdout` /
/// `stderr` through `?? ""` (and `String()` in the join), `truncated` JS
/// truthy, `exitCode` as sent (`None`: missing), `signal` when `!= null`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShellOut {
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub exit_code: Option<Value>,
    pub signal: Option<String>,
}

impl ShellOut {
    /// `j.exitCode === 0`.
    pub fn exited_zero(&self) -> bool {
        self.exit_code
            .as_ref()
            .and_then(Value::as_f64)
            .is_some_and(|n| n == 0.)
    }

    /// `${j.exitCode}`: `undefined` when missing.
    pub fn exit_text(&self) -> String {
        match &self.exit_code {
            None => "undefined".into(),
            Some(v) => crate::data::js_string_of(v),
        }
    }
}

/// `Number(s)` for a string: JS whitespace trimmed, empty is 0, the
/// `Infinity` spellings, `0x` / `0o` / `0b` integers and decimal literals;
/// anything else NaN.
pub fn js_number_of(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                return f64::NAN;
            }
            return digits.chars().fold(0f64, |n, c| {
                n * radix as f64 + c.to_digit(radix).unwrap_or(0) as f64
            });
        }
    }
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    let decimal = !body.is_empty()
        && body
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
        && body
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == '.');
    if !decimal {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}
