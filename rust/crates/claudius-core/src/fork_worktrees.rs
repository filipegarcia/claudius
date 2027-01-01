//! `lib/server/fork-worktrees.ts` and `lib/shared/fork-worktree.ts` (D05):
//! the git worktree `POST /api/sessions/fork` carves off for a `/fork`
//! (`worktree: true`), and the index that maps the fork to it, which
//! [`crate::trusted_cwd::fork_worktree_cwd`] reads when the fork is opened.
//!
//! The worktree is `~/.claude/.claudius/fork-worktrees/fork-<slug>` on a new
//! branch `claudius/fork-<slug>` off the source repo's `HEAD`; it is never
//! removed here. `index.json` is read as `JSON.parse` reads it and written
//! back as `JSON.stringify(idx, null, 2)` with no newline and `version: 1`,
//! through a temp file renamed over it ([`atomic_write::replace`]). The fork
//! goes in as a JS property assignment: an object gains (or replaces) the
//! key; an array takes a property `JSON.stringify` never writes, so nothing
//! is recorded.
//!
//! CC 2.1.335 (f5c5aa40, 3a1cb9bd): only a missing index is an empty one.
//! Any other read error is an `Err`, so nothing writes over a file it
//! couldn't read: [`create_fork_worktree`] checks the index reads before it
//! makes the worktree (and refuses with `couldn't read the fork worktree
//! index (<code>)`), and a read that fails when the fork is recorded skips
//! the record, logged. A file that reads but isn't an index (doesn't parse,
//! or has no `forks` object) is moved aside to `index.json.corrupt-<ms>` and
//! the index starts fresh. Replayed against the TS in
//! `tests/worktrees_golden.rs`, `tests/fork_worktree_index_io.rs` and
//! `claudius-server/tests/worktrees_fork.rs`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use claudius_agent::js;
use serde_json::{Map, Value, json};

use crate::exec_file::{ErrorCode, ExecFileError, ExecFileOptions, ExecFileOutput, exec_file};
use crate::node_fs::FsError;
use crate::workspace_relocate::{SessionKey, list_workspace_session_ids};
use crate::{atomic_write, git, js_string, log, node_fs, node_path, now_ms, paths};

/// Why a bare repository's root gets no worktree.
pub const BARE_REASON: &str = "this is a bare repository's root, which has no working tree";
/// Why a repository whose `HEAD` is unborn gets no worktree.
pub const NO_COMMITS_REASON: &str = "the repository has no commits yet";
/// `MAX_REASON_CHARS`, in UTF-16 units.
const MAX_REASON_CHARS: usize = 120;

/// `forkSlug(sessionId)`: the id's ASCII letters and digits, the first 8,
/// lower-cased; `"session"` when there are none.
pub fn fork_slug(session_id: &str) -> String {
    let cleaned: String = session_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    if cleaned.is_empty() {
        "session".into()
    } else {
        cleaned.to_ascii_lowercase()
    }
}

/// `forkWorktreeIds(sessionId)`: `(branch, dirName)`.
pub fn fork_worktree_ids(session_id: &str) -> (String, String) {
    let slug = fork_slug(session_id);
    (format!("claudius/fork-{slug}"), format!("fork-{slug}"))
}

/// `/^(fatal|error):/i` (ASCII case folding only, as a non-`u` regex
/// folds): the prefix's length.
fn failure_prefix(line: &str) -> Option<usize> {
    let head = line.get(..6)?;
    (head.eq_ignore_ascii_case("fatal:") || head.eq_ignore_ascii_case("error:")).then_some(6)
}

/// `worktreeFailureReason(stderr)`: the first `fatal:` / `error:` line of a
/// failed `git worktree add` (else the first non-blank line), the prefix and
/// the JS whitespace after it dropped, runs of JS whitespace made one space,
/// trimmed, and cut to 119 UTF-16 units plus `…` past 120 (a cut through a
/// surrogate pair leaves the high half, as a [`js_string`] stand-in);
/// `"git worktree add failed"` when nothing is left.
pub fn worktree_failure_reason(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .split('\n')
        .map(js::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let line = lines
        .iter()
        .find(|l| failure_prefix(l).is_some())
        .or(lines.first())
        .copied()
        .unwrap_or("");
    let rest = match failure_prefix(line) {
        Some(n) => line[n..].trim_start_matches(js::is_whitespace),
        None => line,
    };
    let mut collapsed = String::with_capacity(rest.len());
    let mut in_space = false;
    for c in rest.chars() {
        if js::is_whitespace(c) {
            if !in_space {
                collapsed.push(' ');
            }
            in_space = true;
        } else {
            collapsed.push(c);
            in_space = false;
        }
    }
    let cleaned = js::trim(&collapsed);
    if cleaned.is_empty() {
        return "git worktree add failed".into();
    }
    let units = js_string::units(cleaned);
    if units.len() > MAX_REASON_CHARS {
        format!("{}…", js_string::from_units(&units[..MAX_REASON_CHARS - 1]))
    } else {
        cleaned.to_owned()
    }
}

/// `ForkWorktreeInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForkWorktreeInfo {
    pub path: String,
    pub branch: String,
    /// The source had uncommitted changes, which the worktree (cut from
    /// `HEAD`) doesn't carry; `None` (`null`) when `git status` failed, so
    /// nobody knows (CC 2.1.321 / 2.1.323).
    pub dirty: Option<bool>,
}

impl ForkWorktreeInfo {
    /// `{path, branch, dirty}` (`dirty: null` when unknown).
    pub fn to_json(&self) -> Value {
        json!({"path": self.path, "branch": self.branch, "dirty": self.dirty})
    }
}

/// `ForkWorktreeResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForkWorktree {
    /// `{ok: true, worktree}`.
    Created(ForkWorktreeInfo),
    /// `{ok: false, reason?}`: a reason when the source is a git repo (or a
    /// bare one) whose worktree couldn't be made; none for a non-git source.
    Failed(Option<String>),
}

/// `forkWorktreesRoot()`: `join(homedir(), ".claude", ".claudius",
/// "fork-worktrees")`.
pub fn fork_worktrees_root() -> String {
    let home = paths::home_dir();
    node_path::join(&[
        &home.to_string_lossy(),
        ".claude",
        ".claudius",
        "fork-worktrees",
    ])
}

/// `execFileP("git", ["-C", dir, ...args], { timeout })`.
async fn git_c(dir: &str, args: &[&str], timeout_ms: u64) -> Result<String, String> {
    let mut argv = vec!["-C", dir];
    argv.extend_from_slice(args);
    let opts = ExecFileOptions {
        timeout_ms,
        ..ExecFileOptions::default()
    };
    exec_file("git", &argv, opts)
        .await
        .map(|o| o.stdout)
        .map_err(|e| e.stderr)
}

/// `dirty` from `git status --porcelain`: any output but whitespace; output
/// past `execFile`'s 1 MiB `maxBuffer` is proof of a dirty tree; any other
/// failure (a corrupt index, the 5 s timeout) is `None`, "couldn't check".
fn dirty_from(status: &Result<ExecFileOutput, ExecFileError>) -> Option<bool> {
    match status {
        Ok(out) => Some(!js::trim(&out.stdout).is_empty()),
        Err(e) => matches!(&e.code, ErrorCode::Name(n) if n == "ERR_CHILD_PROCESS_STDIO_MAXBUFFER")
            .then_some(true),
    }
}

/// `isBareRepository(cwd)`: `rev-parse --is-bare-repository` says `true`.
async fn is_bare_repository(cwd: &str) -> bool {
    git_c(cwd, &["rev-parse", "--is-bare-repository"], 5_000)
        .await
        .is_ok_and(|out| js::trim(&out) == "true")
}

/// `createForkWorktree(sourceCwd, forkId)`: the worktree off `HEAD` of
/// `source_cwd`'s repo, recorded in the index. An index that can't be read
/// refuses the fork before `git` runs; one that can't be re-read or written
/// once the worktree exists leaves the fork unrecorded (logged). `Err` is a
/// throw (the root can't be made), which the route treats as no worktree
/// and no reason.
pub async fn create_fork_worktree(source_cwd: &str, fork_id: &str) -> Result<ForkWorktree, String> {
    let Some(repo_root) = git::get_repo_root(source_cwd).await else {
        // `--show-toplevel` fails at a bare repository's root as it does
        // outside a repo.
        if is_bare_repository(source_cwd).await {
            return Ok(ForkWorktree::Failed(Some(BARE_REASON.into())));
        }
        return Ok(ForkWorktree::Failed(None));
    };
    let (branch, dir_name) = fork_worktree_ids(fork_id);
    // Path-injection barrier, as in the TS: resolved under the root and
    // checked right above the git and fs calls (`dir_name` is a slug).
    let root = fork_worktrees_root();
    let target = node_path::resolve(&[&root, &dir_name]);
    if !target.starts_with(&format!("{root}/")) {
        return Ok(ForkWorktree::Failed(None));
    }
    if git_c(
        &repo_root,
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        5_000,
    )
    .await
    .is_err()
    {
        return Ok(ForkWorktree::Failed(Some(NO_COMMITS_REASON.into())));
    }
    // Non-fatal: the fork goes ahead whatever the status says.
    let status_opts = ExecFileOptions {
        timeout_ms: 5_000,
        ..ExecFileOptions::default()
    };
    let dirty = dirty_from(
        &exec_file(
            "git",
            &["-C", &repo_root, "status", "--porcelain"],
            status_opts,
        )
        .await,
    );
    // CC 2.1.323: refuse a checkout whose .git holds links or hard links.
    // When the git dirs can't be resolved, or an entry can't be read, the
    // check is skipped and `worktree add` reports its own error.
    if let Ok(out) = git_c(
        &repo_root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
        5_000,
    )
    .await
    {
        let mut lines = out.split('\n').map(js::trim);
        let (git_dir, common_dir) = (lines.next().unwrap_or(""), lines.next().unwrap_or(""));
        if !git_dir.is_empty() && !common_dir.is_empty() {
            let dot_git = node_path::join(&[&repo_root, ".git"]);
            if let Ok(Some(escape)) =
                worktree_write_escape(git_dir, common_dir, &branch, Some(&dot_git))
            {
                let rel = node_path::relative(&repo_root, &escape);
                let shown = if !rel.is_empty() && !rel.starts_with("..") {
                    rel
                } else {
                    escape
                };
                return Ok(ForkWorktree::Failed(Some(fork_link_refusal_reason(&shown))));
            }
        }
    }
    // CC 2.1.335: the index must read BEFORE the worktree is made, or
    // recording the fork would mean writing over it (and the worktree and
    // branch would be left behind).
    if let Err(e) = read_index() {
        return Ok(ForkWorktree::Failed(Some(index_read_failure_reason(&e))));
    }
    node_fs::mkdir_recursive(&root, 0o777).map_err(|e| e.message)?;
    if let Err(stderr) = git_c(
        &repo_root,
        &["worktree", "add", "-b", &branch, &target, "HEAD"],
        20_000,
    )
    .await
    {
        return Ok(ForkWorktree::Failed(Some(worktree_failure_reason(&stderr))));
    }
    // Re-read right before the write (another fork may have landed). A
    // failure skips the record rather than dropping every other fork: the
    // fork runs in its worktree, it just isn't remembered for a resume.
    let _one = changing_index();
    let recorded = read_index().and_then(|mut forks| {
        if let Value::Object(m) = &mut forks {
            let assoc = json!({"cwd": target, "branch": branch, "sourceCwd": repo_root});
            m.insert(fork_id.to_owned(), assoc);
        }
        // An array takes a non-index property `JSON.stringify` leaves out.
        write_index(&forks)
    });
    if let Err(e) = recorded {
        tracing::warn!(
            target: log::API,
            "[fork-worktrees] worktree {target} created but not recorded: {}",
            e.message
        );
    }
    Ok(ForkWorktree::Created(ForkWorktreeInfo {
        path: target,
        branch,
        dirty,
    }))
}

/// `forkLinkRefusalReason(shownPath)`: the fork toast's reason for a
/// checkout [`worktree_write_escape`] refuses.
pub fn fork_link_refusal_reason(shown_path: &str) -> String {
    format!(
        "{shown_path} is a link or hard link, as in git-new-workdir or cp -al copies \u{2014} use a plain clone"
    )
}

/// `lstatOrMissing(p)`: `Ok(None)` for a missing entry (`ENOENT`); any other
/// error is "couldn't check".
fn lstat_or_missing(p: &str) -> Result<Option<std::fs::Metadata>, ()> {
    match std::fs::symlink_metadata(p) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

/// `st.nlink`.
#[cfg(unix)]
fn nlink(m: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(m)
}
#[cfg(not(unix))]
fn nlink(_: &std::fs::Metadata) -> u64 {
    1
}

/// JS `\s` line terminators (where a multiline `^` / `$` matches).
fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `/^\s*refstorage\s*=\s*reftable\s*$/im.test(config)`, by hand: JS `\s`
/// (which spans lines), ASCII case folding (a non-`u` `i` maps no non-ASCII
/// letter onto these), and JS line terminators for `^` and `$`.
fn is_reftable_config(config: &str) -> bool {
    let skip_ws = |s: &str| s.trim_start_matches(js::is_whitespace).len();
    let eat = |s: &'_ str, word: &str| -> Option<usize> {
        let rest = &s[s.len() - skip_ws(s)..];
        let head = rest.get(..word.len())?;
        head.eq_ignore_ascii_case(word)
            .then(|| s.len() - rest.len() + word.len())
    };
    let starts = std::iter::once(0).chain(
        config
            .char_indices()
            .filter(|(_, c)| is_line_terminator(*c))
            .map(|(i, c)| i + c.len_utf8()),
    );
    starts.into_iter().any(|start| {
        let mut at = start;
        for word in ["refstorage", "=", "reftable"] {
            match eat(&config[at..], word) {
                Some(n) => at += n,
                None => return false,
            }
        }
        // `\s*$`: only whitespace before the end or a line terminator.
        config[at..]
            .chars()
            .take_while(|c| js::is_whitespace(*c))
            .any(is_line_terminator)
            || config[at..]
                .trim_start_matches(js::is_whitespace)
                .is_empty()
    })
}

/// `worktreeWriteEscape(gitDir, commonDir, branch, { dotGit })` (CC 2.1.323
/// parity in the TS): the first entry through which `git worktree add -b
/// <branch>` could write outside the repository, or `None`. The checkout's
/// `.git` must not be a link, the git and common dirs must be folders, each
/// folder on the way to the branch's ref and reflog (and `worktrees/`) must
/// be a plain folder, and `packed-refs` and an existing ref must be plain
/// files with one name; the ref must not be a `ref:` or hold a path. A
/// reftable repository checks only `reftable/tables.list` and `worktrees/`.
/// Missing entries are fine; `Err` is an entry that can't be read.
fn worktree_write_escape(
    git_dir: &str,
    common_dir: &str,
    branch: &str,
    dot_git: Option<&str>,
) -> Result<Option<String>, ()> {
    if let Some(dot_git) = dot_git
        && lstat_or_missing(dot_git)?.is_some_and(|st| st.file_type().is_symlink())
    {
        return Ok(Some(dot_git.to_owned()));
    }
    for dir in [common_dir, git_dir] {
        match lstat_or_missing(dir)? {
            Some(st) if !st.file_type().is_symlink() && st.is_dir() => {}
            _ => return Ok(Some(dir.to_owned())),
        }
    }
    let config =
        node_fs::read_to_string(&node_path::join(&[common_dir, "config"])).unwrap_or_default();
    let reftable = is_reftable_config(&config);
    let parts: Vec<&str> = branch.split('/').collect();
    let chains: Vec<(&str, Vec<&str>)> = if reftable {
        vec![
            (common_dir, vec!["reftable", "tables.list"]),
            (common_dir, vec!["worktrees"]),
        ]
    } else {
        let mut reflog = vec!["logs", "refs", "heads"];
        reflog.extend(&parts);
        let mut ref_dirs = vec!["refs", "heads"];
        ref_dirs.extend(&parts[..parts.len() - 1]);
        vec![
            (common_dir, reflog),
            (git_dir, vec!["logs", "HEAD"]),
            (common_dir, ref_dirs),
            (common_dir, vec!["worktrees"]),
        ]
    };
    for (base, segments) in &chains {
        for i in 1..=segments.len() {
            let mut args = vec![*base];
            args.extend(&segments[..i]);
            let p = node_path::join(&args);
            let Some(st) = lstat_or_missing(&p)? else {
                break; // missing: git creates it
            };
            let ft = st.file_type();
            if ft.is_symlink() {
                return Ok(Some(p));
            }
            if i == segments.len() && ft.is_file() {
                if nlink(&st) > 1 {
                    return Ok(Some(p));
                }
            } else if !ft.is_dir() {
                return Ok(Some(p));
            }
        }
    }
    if reftable {
        return Ok(None);
    }
    let mut ref_args = vec![common_dir, "refs", "heads"];
    ref_args.extend(parts.iter().copied());
    let ref_path = node_path::join(&ref_args);
    for p in [
        node_path::join(&[common_dir, "packed-refs"]),
        ref_path.clone(),
    ] {
        let Some(st) = lstat_or_missing(&p)? else {
            continue;
        };
        if st.file_type().is_symlink() || !st.file_type().is_file() || nlink(&st) > 1 {
            return Ok(Some(p));
        }
        if p == ref_path {
            let text = node_fs::read_to_string(&p).map_err(|_| ())?;
            if text.starts_with("ref:") || text.contains(['\\', '/']) {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

/// `indexFile()`: `join(forkWorktreesRoot(), "index.json")`.
pub fn index_file() -> String {
    node_path::join(&[&fork_worktrees_root(), "index.json"])
}

/// `readIndex().forks`: `{}` for a missing file (`ENOENT`); any other read
/// error is `Err`. A file that reads is the parsed `forks` when the file is
/// an object whose `forks` is an object or an array; anything else (no JSON,
/// a primitive or missing `forks`) is renamed to `index.json.corrupt-<ms>`
/// (a failed rename is the `Err`), logged, and reads as `{}`.
pub fn read_index() -> Result<Value, FsError> {
    let file = index_file();
    let raw = match node_fs::read_to_string(&file) {
        Ok(raw) => raw,
        Err(e) if e.is_not_found() => return Ok(Value::Object(Map::new())),
        Err(e) => return Err(e),
    };
    if let Ok(Value::Object(mut parsed)) = js_string::parse(&raw)
        && let Some(forks @ (Value::Object(_) | Value::Array(_))) = parsed.remove("forks")
    {
        return Ok(forks);
    }
    let aside = format!("{file}.corrupt-{}", now_ms());
    node_fs::rename(&file, &aside)?;
    tracing::warn!(
        target: log::API,
        "[fork-worktrees] {file} is not a fork worktree index; moved it to {aside}"
    );
    Ok(Value::Object(Map::new()))
}

/// Held from reading the index to writing it: of two forks at once, the TS
/// can lose one's record (GF216). Not across an `await`.
fn changing_index() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `writeIndex({version: 1, forks})`: the root made, then the index saved
/// through a temp file ([`atomic_write::replace`]).
fn write_index(forks: &Value) -> Result<(), FsError> {
    node_fs::mkdir_recursive(&fork_worktrees_root(), 0o777)?;
    let text = js_string::stringify_pretty(&json!({"version": 1, "forks": forks}));
    atomic_write::replace(&index_file(), &text)
}

/// `indexReadFailureReason(err)`: the fork toast's reason when the index
/// can't be read.
pub fn index_read_failure_reason(e: &FsError) -> String {
    match &e.code {
        Some(code) => format!("couldn't read the fork worktree index ({code})"),
        None => "couldn't read the fork worktree index".to_owned(),
    }
}

/// `inheritForkWorktree(sourceId, forkId)` (CC 2.1.341): a rewind (or any
/// fork without its own worktree) copies the source's fork-worktree
/// association into the index so it resumes in the same worktree instead of
/// the main checkout its transcript starts in. Best-effort: a read or write
/// failure logs a warning and returns `None`, leaving the fork on the
/// transcript's cwd. Returns the inherited worktree `cwd` when one was
/// copied, or `None`.
pub fn inherit_fork_worktree(source_id: &str, fork_id: &str) -> Option<String> {
    let _one = changing_index();
    let copied = (|| -> Result<Option<String>, FsError> {
        let mut forks = read_index()?;
        let Value::Object(m) = &mut forks else {
            return Ok(None);
        };
        let Some(assoc) = m.get(source_id).filter(|v| js::truthy(v)).cloned() else {
            return Ok(None);
        };
        if m.get(fork_id).is_some_and(js::truthy) {
            return Ok(None);
        }
        let cwd = assoc.get("cwd").and_then(Value::as_str).map(str::to_owned);
        let copy = match assoc {
            Value::Object(obj) => Value::Object(obj),
            _ => Value::Object(Map::new()),
        };
        m.insert(fork_id.to_owned(), copy);
        write_index(&forks)?;
        Ok(cwd)
    })();
    match copied {
        Ok(cwd) => cwd,
        Err(e) => {
            tracing::warn!(
                target: log::API,
                "[fork-worktrees] couldn't carry {source_id}'s worktree over to {fork_id}: {}",
                e.message
            );
            None
        }
    }
}

/// The sessions that run in a worktree off the workspace at `root`. Their
/// transcripts may be in its folder (GF511).
pub fn forks_of(root: &str) -> Result<Vec<String>, FsError> {
    let forks = read_index()?;
    let mut ids = Vec::new();
    // The index has the repository's top, and the workspace may be below it.
    let mut chats = None;
    for (id, assoc) in forks.as_object().into_iter().flatten() {
        let Some(source) = assoc.get("sourceCwd").and_then(Value::as_str) else {
            continue;
        };
        let of_root = crate::same_folder::same_folder(source, root)
            || root.starts_with(&format!("{source}/"))
                && chats
                    .get_or_insert_with(|| {
                        list_workspace_session_ids(root, None).unwrap_or_default()
                    })
                    .contains(&SessionKey::Str(id.clone()));
        if of_root {
            ids.push(id.clone());
        }
    }
    Ok(ids)
}

/// The repository at `from` was moved to `to`, and its worktrees still name
/// the old place: git can't run in them. `git worktree repair` tells those
/// outside of the folder where it is now; of those inside, it must be told.
/// Nothing while the old one is there too: then `to` is a copy.
pub async fn repair(from: &str, to: &str) -> Result<(), String> {
    let there = |root: &str| std::fs::symlink_metadata(node_path::join(&[root, ".git"])).is_ok();
    if there(from) || !there(to) {
        return Ok(());
    }
    let admin = node_path::join(&[to, ".git", "worktrees"]);
    let mut args = vec!["worktree".to_owned(), "repair".to_owned()];
    for name in node_fs::readdir(&admin).unwrap_or_default() {
        let file = node_path::join(&[&admin, &name, "gitdir"]);
        let text = node_fs::read_to_string(&file).unwrap_or_default();
        let inside = text.trim().strip_prefix(&format!("{from}/"));
        if let Some(rest) = inside.and_then(|p| p.strip_suffix("/.git")) {
            args.push(node_path::resolve(&[to, rest]));
        }
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let failed = |stderr: String| worktree_failure_reason(&stderr).to_string();
    git_c(to, &args, 20_000).await.map(drop).map_err(failed)
}

/// The folder `from_root` is now `to_root`: the forks made from it belong to
/// the workspace there (GF500). One whose worktree was in the old folder and
/// is only in the new one now is looked for there. Not in the TS.
pub fn source_moved(from_root: &str, to_root: &str) -> Result<(), FsError> {
    let _one = changing_index();
    let mut forks = read_index()?;
    let Value::Object(m) = &mut forks else {
        return Ok(());
    };
    let mut changed = false;
    for assoc in m.values_mut().filter_map(Value::as_object_mut) {
        let source = assoc.get("sourceCwd").and_then(Value::as_str);
        if !source.is_some_and(|s| s != to_root && crate::same_folder::same_folder(s, from_root)) {
            continue;
        }
        assoc.insert("sourceCwd".into(), json!(to_root));
        changed = true;
        let cwd = assoc.get("cwd").and_then(Value::as_str).unwrap_or("");
        let inside = cwd.strip_prefix(&format!("{from_root}/"));
        if let Some(moved) = inside.map(|rest| node_path::resolve(&[to_root, rest]))
            && !is_dir(cwd)
            && is_dir(&moved)
        {
            assoc.insert("cwd".into(), json!(moved));
        }
    }
    if changed { write_index(&forks) } else { Ok(()) }
}

fn is_dir(p: &str) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_dir())
}

/// Where the fork `session_id` runs, `(cwd, sourceCwd)`; `None` when it isn't
/// a fork with a worktree. The TS takes a worktree that is gone, one whose
/// record was lost and an index that can't be read for no worktree, and the
/// fork goes on in the main checkout (GF498). Here a folder that is gone is
/// still the answer, and the start then says that it is. `Err` says that the
/// index can't be read, where that matters.
pub fn fork_home(session_id: &str) -> Result<Option<(String, Option<String>)>, String> {
    let index = read_index();
    let assoc = index.as_ref().ok().and_then(|f| f.get(session_id));
    if let Some(cwd) = assoc.and_then(|a| a.get("cwd")).and_then(Value::as_str) {
        let source = assoc.and_then(|a| a.get("sourceCwd"));
        let source = source.and_then(Value::as_str).map(str::to_owned);
        return Ok(Some((cwd.to_owned(), source)));
    }
    // Its own folder has its name.
    let root = fork_worktrees_root();
    let own = node_path::join(&[&root, &fork_worktree_ids(session_id).1]);
    if let Ok(link) = node_fs::read_to_string(&node_path::join(&[&own, ".git"])) {
        let git_dir = link.trim().strip_prefix("gitdir: ");
        let source = git_dir.and_then(|g| g.split_once("/.git/worktrees/"));
        return Ok(Some((own, source.map(|(repo, _)| repo.to_owned()))));
    }
    let Err(e) = index else {
        return Ok(None);
    };
    // A rewind of a fork runs in the fork's.
    let transcript = crate::sessions_store::transcript_file(session_id, None);
    let text = transcript.and_then(|f| crate::transcript::read_file(&f).ok());
    if text.is_some_and(|t| t.contains(&format!("{root}/fork-"))) {
        return Err(format!(
            "This chat may have its own worktree, but {}. Nothing was started.",
            index_read_failure_reason(&e)
        ));
    }
    Ok(None)
}

/// `forkWorktreeCwd(sessionId)` → `(cwd, sourceCwd)` when the fork's
/// worktree still exists (`fs.stat`: a folder). `sourceCwd` is `None` when
/// absent or not a string (the TS still uses `cwd` and matches no
/// workspace). `Err` is [`read_index`]'s, which every caller takes for no
/// worktree (`.catch(() => null)`).
pub fn fork_worktree_cwd(session_id: &str) -> Result<Option<(String, Option<String>)>, FsError> {
    let forks = read_index()?;
    let Some(assoc) = forks.as_object().and_then(|m| m.get(session_id)) else {
        return Ok(None);
    };
    let Some(cwd) = assoc.get("cwd").and_then(Value::as_str) else {
        return Ok(None);
    };
    if !is_dir(cwd) {
        return Ok(None);
    }
    let source = assoc
        .get("sourceCwd")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(Some((cwd.to_owned(), source)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CC 2.1.321 / 2.1.323: a failed status is unknown, not clean; one past
    /// `maxBuffer` (on either stream) is dirty.
    #[test]
    fn dirty_reads_the_status_outcome() {
        let ok = |stdout: &str| {
            Ok(ExecFileOutput {
                stdout: stdout.into(),
                stderr: String::new(),
            })
        };
        let failed = |code: ErrorCode| {
            Err(ExecFileError {
                message: "x".into(),
                code,
                stdout: " M a\n".into(),
                stderr: String::new(),
            })
        };
        assert_eq!(dirty_from(&ok("")), Some(false));
        assert_eq!(dirty_from(&ok(" \n\u{a0}\n")), Some(false));
        assert_eq!(dirty_from(&ok("?? a\n")), Some(true));
        let maxbuffer = ErrorCode::Name("ERR_CHILD_PROCESS_STDIO_MAXBUFFER".into());
        assert_eq!(dirty_from(&failed(maxbuffer)), Some(true));
        // The timeout's SIGTERM, a failed exit, a spawn error.
        for code in [
            ErrorCode::Null,
            ErrorCode::Exit(128),
            ErrorCode::Name("ENOENT".into()),
            ErrorCode::Undefined,
        ] {
            assert_eq!(dirty_from(&failed(code)), None);
        }
    }

    #[test]
    fn slugs_and_ids() {
        assert_eq!(fork_slug("ABCDEF12-3456"), "abcdef12");
        assert_eq!(fork_slug("--"), "session");
        assert_eq!(
            fork_worktree_ids("a-b"),
            ("claudius/fork-ab".into(), "fork-ab".into())
        );
    }

    #[test]
    fn reasons() {
        assert_eq!(worktree_failure_reason(""), "git worktree add failed");
        assert_eq!(
            worktree_failure_reason("Preparing\nERROR:  a \t b \n"),
            "a b"
        );
        let long = format!("fatal: {}", "x".repeat(130));
        let got = worktree_failure_reason(&long);
        assert_eq!(js_string::len16(&got), 120);
        assert!(got.ends_with('…'));
    }

    /// `/^\s*refstorage\s*=\s*reftable\s*$/im`, each answer from node 22.
    #[test]
    fn reftable_config_reads_as_the_js_regex() {
        let cases = [
            ("[extensions]\n\trefstorage = reftable\n", true),
            ("[extensions]\n\trefStorage=REFTABLE", true),
            ("refstorage = reftable x\n", false),
            ("refstorage = reftables\n", false),
            ("#refstorage = reftable\n", false),
            ("refstorage\n= reftable\n", true),
            ("refstorage =\n\n reftable \n\n", true),
            ("\r\n  refstorage = reftable\r\n", true),
            ("\u{2028}refstorage = reftable\u{2029}x", true),
            ("\u{feff}refstorage = reftable", true),
            ("\u{85}refstorage = reftable", false),
            ("refstorage = reftable\u{85}", false),
            ("refstorage = reftable\u{a0}\u{3000}", true),
            ("x refstorage = reftable", false),
            ("\u{17f}refstorage = reftable", false),
            ("refstorage = reftable \u{a0} y\n", false),
            ("", false),
            ("refstorage = files\n", false),
            ("\trefstorage\t=\treftable\t\r", true),
            ("x\u{2028}refstorage = reftable", true),
            ("x\u{2029}refstorage = reftable", true),
            ("x\rrefstorage = reftable", true),
            ("refstorage = reftable\r x", true),
            ("refstorage = reftable\u{2028} x", true),
        ];
        for (config, want) in cases {
            assert_eq!(is_reftable_config(config), want, "{config:?}");
        }
    }

    /// The rules no recording reaches: the ref itself (its name holds the
    /// fork's random slug), the git / common dirs, and entries that can't be
    /// read.
    #[cfg(unix)]
    #[test]
    fn write_escapes_the_recordings_miss() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap().to_owned();
        let git = format!("{root}/repo/.git");
        let at = |p: &str| format!("{git}/{p}");
        std::fs::create_dir_all(at("refs/heads/claudius")).unwrap();
        let escape = |branch: &str| worktree_write_escape(&git, &git, branch, None);
        assert_eq!(escape("claudius/fork-a"), Ok(None), "nothing there yet");
        for (text, refused) in [
            ("0123abc\n", false),
            ("ref: refs/heads/main\n", true),
            ("ref:main", true),
            ("refs/heads/x\n", true),
            ("a\\b", true),
            ("", false),
        ] {
            std::fs::write(at("refs/heads/claudius/fork-a"), text).unwrap();
            let want = refused.then(|| at("refs/heads/claudius/fork-a"));
            assert_eq!(escape("claudius/fork-a"), Ok(want), "{text:?}");
        }
        // A ref that is a folder, or a hard-linked one.
        std::fs::remove_file(at("refs/heads/claudius/fork-a")).unwrap();
        std::fs::create_dir(at("refs/heads/claudius/fork-a")).unwrap();
        assert_eq!(
            escape("claudius/fork-a"),
            Ok(Some(at("refs/heads/claudius/fork-a")))
        );
        std::fs::remove_dir(at("refs/heads/claudius/fork-a")).unwrap();
        std::fs::write(at("refs/heads/claudius/fork-a"), "0123\n").unwrap();
        std::fs::hard_link(at("refs/heads/claudius/fork-a"), format!("{root}/copy")).unwrap();
        assert_eq!(
            escape("claudius/fork-a"),
            Ok(Some(at("refs/heads/claudius/fork-a")))
        );
        std::fs::remove_file(at("refs/heads/claudius/fork-a")).unwrap();
        // A hard-linked reflog, and a reflog folder that is a file.
        std::fs::create_dir_all(at("logs/refs/heads/claudius")).unwrap();
        std::fs::hard_link(
            format!("{root}/copy"),
            at("logs/refs/heads/claudius/fork-a"),
        )
        .unwrap();
        assert_eq!(
            escape("claudius/fork-a"),
            Ok(Some(at("logs/refs/heads/claudius/fork-a")))
        );
        assert_eq!(escape("claudius/fork-b"), Ok(None));
        assert_eq!(
            escape("claudius/fork-a/deeper"),
            Ok(Some(at("logs/refs/heads/claudius/fork-a")))
        );
        std::fs::remove_file(at("logs/refs/heads/claudius/fork-a")).unwrap();
        // `logs/HEAD` sits under the git dir, not the common dir.
        let other = format!("{root}/wt");
        std::fs::create_dir_all(format!("{other}/logs/HEAD")).unwrap();
        assert_eq!(
            worktree_write_escape(&other, &git, "claudius/fork-a", None),
            Ok(None),
            "a folder where a file goes is no link"
        );
        std::fs::remove_dir(format!("{other}/logs/HEAD")).unwrap();
        std::os::unix::fs::symlink(&root, format!("{other}/logs/HEAD")).unwrap();
        assert_eq!(
            worktree_write_escape(&other, &git, "claudius/fork-a", None),
            Ok(Some(format!("{other}/logs/HEAD")))
        );
        // The git and common dirs must be real folders; a missing `.git` or
        // one that is a plain folder is fine.
        assert_eq!(
            worktree_write_escape(&format!("{root}/none"), &git, "b", None),
            Ok(Some(format!("{root}/none")))
        );
        std::os::unix::fs::symlink(&git, format!("{root}/linked")).unwrap();
        assert_eq!(
            worktree_write_escape(&git, &format!("{root}/linked"), "b", None),
            Ok(Some(format!("{root}/linked")))
        );
        assert_eq!(
            worktree_write_escape(&git, &git, "b", Some(&format!("{root}/nope/.git"))),
            Ok(None)
        );
        assert_eq!(worktree_write_escape(&git, &git, "b", Some(&git)), Ok(None));
        assert_eq!(
            worktree_write_escape(&git, &git, "b", Some(&format!("{root}/linked"))),
            Ok(Some(format!("{root}/linked")))
        );
        // An entry that can't be read (`ENOTDIR` under a file) is "couldn't
        // check", not a link.
        std::fs::write(at("refs/heads/plain"), "0123\n").unwrap();
        assert_eq!(escape("plain/fork-a"), Err(()));
        // A reftable repository checks only its table list and `worktrees/`.
        std::fs::write(at("config"), "[extensions]\n\trefstorage = reftable\n").unwrap();
        assert_eq!(escape("plain/fork-a"), Ok(None));
        std::fs::create_dir_all(at("reftable")).unwrap();
        std::fs::write(at("reftable/tables.list"), "").unwrap();
        std::fs::hard_link(at("reftable/tables.list"), format!("{root}/tables")).unwrap();
        assert_eq!(escape("b"), Ok(Some(at("reftable/tables.list"))));
        std::fs::remove_file(format!("{root}/tables")).unwrap();
        std::fs::write(at("worktrees"), "").unwrap();
        assert_eq!(escape("b"), Ok(None), "a file passes; git fails on it");
        std::fs::remove_file(at("worktrees")).unwrap();
        std::os::unix::fs::symlink(&root, at("worktrees")).unwrap();
        assert_eq!(escape("b"), Ok(Some(at("worktrees"))));
    }

    #[test]
    fn link_refusal_reason() {
        assert_eq!(
            fork_link_refusal_reason(".git"),
            ".git is a link or hard link, as in git-new-workdir or cp -al copies \u{2014} use a plain clone"
        );
    }
}
