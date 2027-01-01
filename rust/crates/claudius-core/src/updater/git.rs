//! `lib/server/updater/git.ts`: a `git` runner aimed at the install root
//! (never a workspace cwd), with interactive prompts off and the standard
//! install dirs on `PATH`, the read-only helpers the check needs (D27a), and
//! `apply`'s pull / stash / heal helpers plus `spawnStreamed` (D27b).

use std::time::Duration;

use claudius_agent::js;

use crate::exec_file::ExecFileOutput;
use crate::updater::child::{self, Bounds};
use crate::updater::settings::is_ref_name;
use crate::updater::spawn_env;
use crate::{js_string, paths};

/// `DEFAULT_TIMEOUT_MS`.
pub const DEFAULT_TIMEOUT_MS: u64 = 15_000;
/// `FETCH_TIMEOUT_MS`.
pub const FETCH_TIMEOUT_MS: u64 = 60_000;
/// `PULL_TIMEOUT_MS`.
pub const PULL_TIMEOUT_MS: u64 = 60_000;
/// `recentCommits`' default `limit`.
pub const RECENT_COMMITS_LIMIT: u32 = 8;

/// `UpdaterGitError`: what the run rejected with, plus the output it
/// attached (`git diff --check` reports its findings on stdout and still
/// exits non-zero).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdaterGitError {
    pub message: String,
    pub stderr: String,
    /// `typeof e.code === "number" ? e.code : null`.
    pub exit_code: Option<i32>,
    pub stdout: String,
}

/// The env `git()` runs with: `{...process.env, GIT_TERMINAL_PROMPT: "0",
/// GIT_ASKPASS: "/bin/echo", PATH: extendedPath(process.env.PATH)}`.
pub fn git_env() -> Vec<(String, String)> {
    let path = std::env::var_os("PATH").map(|p| p.to_string_lossy().into_owned());
    let home = paths::home_dir().to_string_lossy().into_owned();
    vec![
        ("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned()),
        ("GIT_ASKPASS".to_owned(), "/bin/echo".to_owned()),
        (
            "PATH".to_owned(),
            spawn_env::extended_path(path.as_deref(), &home),
        ),
    ]
}

/// `git(args, cwd, timeoutMs)`.
pub async fn git(
    args: &[&str],
    cwd: &str,
    timeout_ms: u64,
) -> Result<ExecFileOutput, UpdaterGitError> {
    git_with_env(args, cwd, timeout_ms, &[]).await
}

/// [`git`] with more in its env.
pub(super) async fn git_with_env(
    args: &[&str],
    cwd: &str,
    timeout_ms: u64,
    more: &[(&str, &str)],
) -> Result<ExecFileOutput, UpdaterGitError> {
    // An argument holding a lone surrogate reaches the OS as Node's UTF-8
    // encoder writes it: U+FFFD.
    let args: Vec<String> = args
        .iter()
        .map(|a| js_string::lossy(a).into_owned())
        .collect();
    let failed = |message: String| UpdaterGitError {
        message,
        stderr: String::new(),
        exit_code: None,
        stdout: String::new(),
    };
    let mut command = tokio::process::Command::new("git");
    command
        .args(&args)
        .current_dir(cwd)
        .envs(git_env())
        .envs(more.iter().copied())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    child::own_group(&mut command);
    let mut child = crate::git::spawn_like_libuv(&mut command)
        .map_err(|e| failed(crate::git::spawn_message("git", &e)))?;
    let bounds = Bounds {
        limit: Duration::from_millis(timeout_ms),
        stoppable: false,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = child::drive(&mut child, bounds, |bytes, stream| match stream {
        Stream::Out => out.extend_from_slice(bytes),
        Stream::Err => err.extend_from_slice(bytes),
    })
    .await;
    let stdout = String::from_utf8_lossy(&out).into_owned();
    let mut stderr = String::from_utf8_lossy(&err).into_owned();
    let exit_code = match code {
        Ok(Some(0)) => return Ok(ExecFileOutput { stdout, stderr }),
        Ok(code) => code,
        Err(why) => {
            stderr.push_str(&why);
            None
        }
    };
    Err(UpdaterGitError {
        message: format!("Command failed: git {}\n{stderr}", args.join(" ")),
        stderr,
        exit_code,
        stdout,
    })
}

async fn run(args: &[&str], cwd: &str) -> Result<ExecFileOutput, UpdaterGitError> {
    git(args, cwd, DEFAULT_TIMEOUT_MS).await
}

/// `isGitCheckout(cwd)`.
pub async fn is_git_checkout(cwd: &str) -> bool {
    run(&["rev-parse", "--is-inside-work-tree"], cwd)
        .await
        .is_ok()
}

/// `currentBranch(cwd)`: `None` is the TS's `null` (a detached HEAD).
pub async fn current_branch(cwd: &str) -> Result<Option<String>, UpdaterGitError> {
    let out = run(&["rev-parse", "--abbrev-ref", "HEAD"], cwd).await?;
    let b = js::trim(&out.stdout);
    Ok((b != "HEAD").then(|| b.to_owned()))
}

/// `headSha(cwd)`.
pub async fn head_sha(cwd: &str) -> Result<String, UpdaterGitError> {
    let out = run(&["rev-parse", "HEAD"], cwd).await?;
    Ok(js::trim(&out.stdout).to_owned())
}

/// What the status page shows of the install root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checkout {
    /// [`is_git_checkout`].
    pub is_repo: bool,
    /// [`head_sha`], `None` when it fails.
    pub head: Option<String>,
    /// [`current_branch`], `None` when it fails too.
    pub branch: Option<String>,
}

/// [`is_git_checkout`], [`head_sha`] and [`current_branch`] in one process,
/// where the TS starts three on every poll (GP39). When git doesn't give all
/// three answers, those still open are asked on their own.
pub async fn checkout(cwd: &str) -> Checkout {
    const ALL: [&str; 5] = [
        "rev-parse",
        "--is-inside-work-tree",
        "HEAD",
        "--abbrev-ref",
        "HEAD",
    ];
    let inside = |line: &str| matches!(line, "true" | "false");
    let is_repo = match run(&ALL, cwd).await {
        Ok(out) => {
            let lines: Vec<&str> = js::trim(&out.stdout).split('\n').collect();
            if let [first, head, branch] = lines[..]
                && inside(first)
            {
                let (head, branch) = (js::trim(head), js::trim(branch));
                return Checkout {
                    is_repo: true,
                    head: Some(head.to_owned()),
                    branch: (branch != "HEAD").then(|| branch.to_owned()),
                };
            }
            None
        }
        // It answers in order: no commit yet, when only the first is there,
        // and no repository at all when none is.
        Err(e) if e.exit_code == Some(128) => match e.stdout.split('\n').next() {
            Some("") | None => Some(false),
            Some(first) => inside(first).then_some(true),
        },
        Err(_) => None,
    };
    let is_repo = match is_repo {
        Some(known) => known,
        None => is_git_checkout(cwd).await,
    };
    if !is_repo {
        return Checkout::default();
    }
    Checkout {
        is_repo,
        head: head_sha(cwd).await.ok(),
        branch: current_branch(cwd).await.unwrap_or(None),
    }
}

/// `revParse(cwd, ref)`.
pub async fn rev_parse(cwd: &str, reference: &str) -> Result<String, UpdaterGitError> {
    let out = run(&["rev-parse", reference], cwd).await?;
    Ok(js::trim(&out.stdout).to_owned())
}

/// `isAncestor(cwd, ancestor, descendant)`: `git merge-base
/// --is-ancestor`'s exit 0; every failure (including an exit 1, which is
/// its "no") is `false`.
pub async fn is_ancestor(cwd: &str, ancestor: &str, descendant: &str) -> bool {
    run(&["merge-base", "--is-ancestor", ancestor, descendant], cwd)
        .await
        .is_ok()
}

/// `isDirty(cwd)`.
pub async fn is_dirty(cwd: &str) -> Result<bool, UpdaterGitError> {
    Ok(!js::trim(&status_text(cwd).await?).is_empty())
}

/// `git status --porcelain`.
pub async fn status_text(cwd: &str) -> Result<String, UpdaterGitError> {
    Ok(run(&["status", "--porcelain"], cwd).await?.stdout)
}

/// Whether a merge was started and not committed.
pub async fn merge_in_progress(cwd: &str) -> bool {
    run(&["rev-parse", "--verify", "--quiet", "MERGE_HEAD"], cwd)
        .await
        .is_ok()
}

/// The error for a remote or branch that isn't a name ([`is_ref_name`]).
fn named(remote: &str, branch: &str) -> Result<(), UpdaterGitError> {
    for (what, value) in [("remote", remote), ("branch", branch)] {
        if !is_ref_name(value) {
            return Err(UpdaterGitError {
                message: format!("the updater's {what} isn't a name: {value}"),
                stderr: String::new(),
                exit_code: None,
                stdout: String::new(),
            });
        }
    }
    Ok(())
}

/// `fetch(cwd, remote, branch)`.
pub async fn fetch(cwd: &str, remote: &str, branch: &str) -> Result<(), UpdaterGitError> {
    named(remote, branch)?;
    git(
        &["fetch", "--quiet", "--no-tags", remote, branch],
        cwd,
        FETCH_TIMEOUT_MS,
    )
    .await
    .map(|_| ())
}

/// `AheadBehind`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AheadBehind {
    pub ahead: f64,
    pub behind: f64,
}

/// `s.split(/\s+/)`, on a string that has been trimmed first (so there are
/// no empty ends); an empty string splits into one empty piece.
fn split_whitespace(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return vec![""];
    }
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(at) = rest.find(js::is_whitespace) {
        out.push(&rest[..at]);
        let tail = &rest[at..];
        let skip = tail
            .find(|c: char| !js::is_whitespace(c))
            .unwrap_or(tail.len());
        rest = &tail[skip..];
    }
    out.push(rest);
    out
}

/// `aheadBehind(cwd, local, upstream)`: `Number(n) || 0` of the first two
/// whitespace-separated fields, each missing one counted as 0.
pub async fn ahead_behind(
    cwd: &str,
    local: &str,
    upstream: &str,
) -> Result<AheadBehind, UpdaterGitError> {
    let out = run(
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{local}...{upstream}"),
        ],
        cwd,
    )
    .await?;
    let fields = split_whitespace(js::trim(&out.stdout));
    let count = |i: usize| {
        fields
            .get(i)
            .map(|f| {
                let n = js::to_number(f);
                if n == 0.0 || n.is_nan() { 0.0 } else { n }
            })
            .unwrap_or(0.0)
    };
    Ok(AheadBehind {
        ahead: count(0),
        behind: count(1),
    })
}

/// `recentCommits(cwd, local, upstream, limit)`: the subject lines, trimmed,
/// blanks dropped; a failed `git log` is no commits at all.
pub async fn recent_commits(cwd: &str, local: &str, upstream: &str, limit: u32) -> Vec<String> {
    let range = format!("{local}..{upstream}");
    let Ok(out) = run(
        &["log", "--pretty=%s", "-n", &limit.to_string(), &range],
        cwd,
    )
    .await
    else {
        return Vec::new();
    };
    out.stdout
        .split('\n')
        .map(js::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `hasUnmergedFiles(cwd)`.
pub async fn has_unmerged_files(cwd: &str) -> Result<bool, UpdaterGitError> {
    let out = run(&["ls-files", "-u"], cwd).await?;
    Ok(!js::trim(&out.stdout).is_empty())
}

/// `/^(.*):\d+: leftover conflict marker$/`'s first group on a trimmed
/// line, when it isn't empty. `.` doesn't match a line terminator, so a
/// line with a `\r` (or U+2028 / U+2029) left in the middle never matches.
fn marker_file(line: &str) -> Option<&str> {
    let rest = line.strip_suffix(": leftover conflict marker")?;
    let digits = rest
        .as_bytes()
        .iter()
        .rev()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let head = &rest[..rest.len() - digits];
    let path = head.strip_suffix(':')?;
    (!path.is_empty() && !path.contains(['\n', '\r', '\u{2028}', '\u{2029}'])).then_some(path)
}

/// `conflictedFiles(cwd)`: the files `git diff --check HEAD --` names as
/// carrying marker residue, sorted and deduplicated. The findings come on
/// stdout, which the non-zero exit carries on the thrown error. The `--`
/// keeps a top-level file or folder named `HEAD` from making the revision
/// ambiguous (exit 128, nothing on stdout: the guard silently off).
pub async fn conflicted_files(cwd: &str) -> Vec<String> {
    let out = match run(&["diff", "--check", "HEAD", "--"], cwd).await {
        Ok(out) => out.stdout,
        Err(e) => e.stdout,
    };
    let mut files: Vec<String> = Vec::new();
    for raw in out.split('\n') {
        if let Some(path) = marker_file(js::trim(raw))
            && !files.iter().any(|f| f == path)
        {
            files.push(path.to_owned());
        }
    }
    // `[...set].sort()`: by UTF-16 code unit, which for these paths is the
    // byte order of their UTF-8 (both are code-point order below U+10000,
    // and surrogate pairs sort after every BMP character either way).
    files.sort_by_key(|f| f.encode_utf16().collect::<Vec<u16>>());
    files
}

/// `hasConflicts(cwd)`: unmerged index entries, or marker residue in
/// tracked content. Any unexpected failure answers `true`.
pub async fn has_conflicts(cwd: &str) -> bool {
    match has_unmerged_files(cwd).await {
        Ok(true) => true,
        Ok(false) => !conflicted_files(cwd).await.is_empty(),
        Err(_) => true,
    }
}

/// `pullFastForward(cwd, remote, branch)`.
pub async fn pull_fast_forward(
    cwd: &str,
    remote: &str,
    branch: &str,
) -> Result<(), UpdaterGitError> {
    named(remote, branch)?;
    git(
        &["pull", "--ff-only", "--quiet", remote, branch],
        cwd,
        PULL_TIMEOUT_MS,
    )
    .await
    .map(|_| ())
}

/// Which pipe a [`spawn_streamed`] line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
}

impl Stream {
    /// `"out"` / `"err"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Stream::Out => "out",
            Stream::Err => "err",
        }
    }
}

/// `spawnStreamed(cmd, args, cwd, onLine, envOverrides)`: run `cmd` with
/// stdin on `/dev/null`, `{...process.env, GIT_TERMINAL_PROMPT: "0",
/// GIT_ASKPASS: "/bin/echo", PATH: extendedPath(), ...overrides}` (an
/// override of `None` deletes the variable), and hand `on_line` each line of
/// either pipe as it arrives: every 64 KiB read decoded as lossy UTF-8 on
/// its own, split on `\n` with one `\r` before it dropped. At `close` the
/// unterminated tail of stdout, then of stderr, comes as a last line. `Ok`
/// is the exit code (1 after a signal); `Err` is Node's spawn error
/// message (`spawn bun ENOENT`), or why it was ended ([`Bounds`]).
pub(super) async fn spawn_streamed(
    cmd: &str,
    args: &[&str],
    cwd: &str,
    env: &[(&str, Option<&str>)],
    bounds: Bounds,
    mut on_line: impl FnMut(&str, Stream),
) -> Result<i32, String> {
    // `normalizeSpawnArguments` refuses a NUL in an argument or the cwd.
    if let Some(i) = args.iter().position(|a| a.contains('\0')) {
        return Err(format!(
            "The argument 'args[{i}]' must be a string without null bytes. Received {}",
            crate::git::node_inspect_string(args[i])
        ));
    }
    let mut command = tokio::process::Command::new(cmd);
    command
        .args(args.iter().map(|a| js_string::lossy(a).into_owned()))
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (k, v) in git_env() {
        command.env(k, v);
    }
    for (k, v) in env {
        match v {
            Some(v) => command.env(k, v),
            None => command.env_remove(k),
        };
    }
    child::own_group(&mut command);
    let mut child = crate::git::spawn_like_libuv(&mut command)
        .map_err(|e| crate::git::spawn_message(cmd, &e))?;
    let (mut out_tail, mut err_tail) = (String::new(), String::new());
    let code = child::drive(&mut child, bounds, |bytes, stream| {
        let tail = match stream {
            Stream::Out => &mut out_tail,
            Stream::Err => &mut err_tail,
        };
        tail.push_str(&String::from_utf8_lossy(bytes));
        flush_lines(tail, stream, &mut on_line);
    })
    .await;
    if !out_tail.is_empty() {
        on_line(&out_tail, Stream::Out);
    }
    if !err_tail.is_empty() {
        on_line(&err_tail, Stream::Err);
    }
    code.map(|c| c.unwrap_or(1))
        .map_err(|why| format!("{cmd} {}: {why}", args.join(" ")))
}

/// `buf.split(/\r?\n/)`: every complete line goes to `on_line`, the rest
/// stays in `buf`.
fn flush_lines(buf: &mut String, stream: Stream, on_line: &mut impl FnMut(&str, Stream)) {
    let Some(last) = buf.rfind('\n') else {
        return;
    };
    let tail = buf.split_off(last + 1);
    for line in buf[..last].split('\n') {
        on_line(line.strip_suffix('\r').unwrap_or(line), stream);
    }
    *buf = tail;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A script without a shebang runs through `/bin/sh`, as Node's
    /// `spawn` runs it off Apple (`git::spawn_like_libuv`; TODO I44e). On
    /// Apple `posix_spawnp` falls back itself, so this can only fail on
    /// Linux.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_script_without_a_shebang_runs_through_sh() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("no-shebang");
        std::fs::write(&script, "printf '%s|' \"$0\" \"$@\"\necho oops >&2\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = script.to_str().unwrap();
        let mut lines = Vec::new();
        let code = spawn_streamed(
            script,
            &["a b", "c"],
            dir.path().to_str().unwrap(),
            &[],
            Bounds {
                limit: Duration::from_secs(60),
                stoppable: false,
            },
            |line, stream| lines.push(format!("{}:{line}", stream.as_str())),
        )
        .await;
        assert_eq!(code, Ok(0));
        assert_eq!(
            lines,
            ["err:oops".to_owned(), format!("out:{script}|a b|c|")]
        );
    }
}
