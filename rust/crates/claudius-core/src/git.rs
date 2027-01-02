//! `lib/server/git.ts`: the exec wrapper every git route runs through, the
//! readers behind `workspaces/[id]/git/{status,diff,show}` (D06), the
//! branch commands behind `git/{branches,branch-compare,branch-delete,
//! branch-rename,checkout}` (D07), the stage / commit / commit-message
//! diff behind `git/{stage,commit,commit-message}` (D08), and how far the
//! branch is behind its base for `git/pr-status`'s `base`
//! ([`get_base_divergence`], CC 2.1.348).
//!
//! The wrapper is TS's `git()` over `execFile("git", args, {cwd, env:
//! gitEnv(), maxBuffer, timeout, encoding: "utf8"})`, with what that implies:
//! * the child inherits the server's environment plus `GIT_OPTIONAL_LOCKS=0`
//!   ([`GIT_ENV`], CC 2.1.314: `git status` no longer refreshes the index
//!   under `index.lock` while the agent runs its own `git add`; commands that
//!   must lock still do), less the pathspec switches ([`GIT_ENV_REMOVED`],
//!   CC 2.1.337: every path is passed as [`literal_pathspec`], which an
//!   inherited `GIT_LITERAL_PATHSPECS=1` would read as part of the name).
//!   Nothing else changes (no `LANG` / `LC_ALL` or pager switches; stdout is
//!   a pipe, so git never pages). The `execFileP` probes
//!   (`--version`, `rev-parse --show-toplevel`, `config --get
//!   remote.origin.url`, `show-ref`) don't set it, as in TS. The child gets
//!   a stdin pipe that stays open until it exits, unless `input` is written
//!   and closed;
//! * stdout and stderr are read in pipe-sized chunks and decoded as UTF-8
//!   with U+FFFD for bad bytes (`setEncoding("utf8")`);
//! * past `maxBuffer` decoded bytes on either stream, or at the timeout, both
//!   streams are closed (what was read so far is kept, including the whole
//!   chunk that crossed the limit) and git gets SIGTERM;
//! * the outcome is the exit Node reports at `close`: an exit code, or the
//!   name of the signal that killed it (`killed by SIGTERM`);
//! * `execFile`'s own argument checks (a NUL byte in an argument or the cwd)
//!   throw before anything is spawned, with Node's message, and spawn errors
//!   read `spawn git ENOENT` (`spawn ENOTDIR` for the errnos `spawn()`
//!   throws itself). An executable without a shebang runs through
//!   `/bin/sh`, as libuv's `execvp` runs it off Apple
//!   ([`ENOEXEC_RUNS_EXECVP`]).
//!
//! The run happens on its own task, so a caller that goes away (a closed
//! request) doesn't stop git, as in Node. [`crate::exec_file`] is
//! `promisify(execFile)` for other programs on the same run.
//!
//! The worktree diffs are plumbing (CC 2.1.314): porcelain `git diff`
//! refreshes the index for stat-dirty files and ignores `GIT_OPTIONAL_LOCKS`
//! for that write, so the worktree view is `diff-files -p`, and the
//! commit-message and branch-against-worktree diffs are `diff-index -p`.
//!
//! User input never reaches git as an option: `diff` passes the path after
//! `--`. Every path after `--` is `:(literal)<path>` ([`literal_pathspec`],
//! CC 2.1.337), so `a[1].txt` names only that file and not `a1.txt` too. `show` has no `--` in TS (`git show <ref>:<path>`), so a ref that
//! starts with `-` would be parsed as an option (`--output=<file>` writes a
//! file); here it is refused with the message git gives an unknown option.
//! The other branch commands take no `--` (in TS or here): every name and
//! ref goes through [`is_valid_ref_name`] first, which refuses a leading
//! `-`, and each argument that carries one starts with a checked name
//! (`<base>..<head>` too) or with `refs/`, so none can be an option. Only
//! the branch-against-worktree diff ends its revision with `--` (CC 2.1.319:
//! a branch named like a top-level file or folder was "ambiguous"), and the
//! base divergence's `rev-list` (its range starts with `HEAD...`; the PR's
//! base is checked the same way and its head must be a hex SHA).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use claudius_agent::{Utf8Decoder, folder, js};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use crate::{js_num, process_group};

/// `MAX_BUFFER`: per stream, in decoded UTF-8 bytes.
pub const MAX_BUFFER: usize = 16 * 1024 * 1024;
/// `TIMEOUT_MS`: local plumbing reads.
pub const TIMEOUT_MS: u64 = 15_000;
/// `HOOK_TIMEOUT_MS`: network operations and anything that runs hooks.
pub const HOOK_TIMEOUT_MS: u64 = 10 * 60_000;
/// `execFile`'s default `maxBuffer`, for the `execFileP` probes.
const EXEC_FILE_MAX_BUFFER: usize = 1024 * 1024;
/// `isGitInstalled`'s `git --version` timeout.
const INSTALLED_TIMEOUT_MS: u64 = 1_500;
/// libuv reads a pipe 64 KiB at a time.
const READ_CHUNK: usize = 64 * 1024;
/// `gitEnv()`'s addition to the server's environment, on every `git()` run
/// and `diffNoIndex` (CC 2.1.314): no optional index refresh under
/// `index.lock`.
pub const GIT_ENV: &[(&str, &str)] = &[("GIT_OPTIONAL_LOCKS", "0")];
/// What `gitEnv()` deletes from the server's environment for the same runs
/// (CC 2.1.337): the switches that change how git parses a pathspec. Every
/// path is passed as [`literal_pathspec`], which `GIT_LITERAL_PATHSPECS=1`
/// would read as part of the name. Nothing is added that hooks would
/// inherit.
pub const GIT_ENV_REMOVED: &[&str] = &[
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
];

/// `literalPathspec(path)` (CC 2.1.337): `:(literal)<path>`. git reads a
/// plain pathspec after `--` as a glob, so `a[1].txt` also matched `a1.txt`
/// and `b*.txt` matched `bb.txt`: the diff showed other files' hunks, and
/// stage / discard / delete acted on them too (`clean -fd -- a[1].txt`
/// deleted an untracked `a1.txt`). Per path rather than
/// `GIT_LITERAL_PATHSPECS=1`, which git hands down to hooks. Not for `diff
/// --no-index` (file paths, not pathspecs) or `show <rev>:<path>`.
pub fn literal_pathspec(path: &str) -> String {
    format!(":(literal){path}")
}

/// `GitError.code`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitErrorCode {
    NotARepo,
    GitMissing,
    GitFailed,
}

impl GitErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            GitErrorCode::NotARepo => "not-a-repo",
            GitErrorCode::GitMissing => "git-missing",
            GitErrorCode::GitFailed => "git-failed",
        }
    }
}

/// `GitError`: `{ code, message }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitError {
    pub code: GitErrorCode,
    pub message: String,
}

impl GitError {
    fn new(code: GitErrorCode, message: impl Into<String>) -> GitError {
        GitError {
            code,
            message: message.into(),
        }
    }
    fn failed(message: impl Into<String>) -> GitError {
        GitError::new(GitErrorCode::GitFailed, message)
    }
}

/// What Node reports at the child's `close`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    /// Killed by a signal Node has a name for.
    Signal(&'static str),
}

/// A successful run's output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitOutput {
    pub stdout: String,
    pub stderr: String,
}

/// TS `GitFailure`: git ran and didn't exit 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitFailure {
    /// `git <verb> exited <code>: <output>` / `git <verb> killed by <signal>…`.
    pub message: String,
    /// The exit code, or -1 when a signal killed it.
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl GitFailure {
    /// `output`: stdout + stderr, trimmed (hook output lands on stdout).
    pub fn output(&self) -> String {
        js::trim(&format!("{}{}", self.stdout, self.stderr)).to_owned()
    }
}

/// Why [`git`] rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExecError {
    /// The call threw before git ran (argument validation, a spawn error):
    /// the thrown error's `message`.
    Thrown(String),
    Failure(GitFailure),
}

impl ExecError {
    /// `err instanceof Error ? err.message : String(err)`.
    pub fn message(&self) -> &str {
        match self {
            ExecError::Thrown(m) => m,
            ExecError::Failure(f) => &f.message,
        }
    }
}

/// `git()`'s options.
#[derive(Clone, Copy, Debug, Default)]
pub struct GitOpts<'a> {
    /// Written to stdin, which is then closed (`commit -F -`).
    pub input: Option<&'a str>,
    /// Defaults to [`TIMEOUT_MS`].
    pub timeout_ms: Option<u64>,
}

/// One finished run, before any caller's success rule.
#[derive(Debug)]
pub(crate) struct Run {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) exit: Exit,
    /// A stream went past `max_buffer` (`execFile`'s maxBuffer error).
    pub(crate) overflow: bool,
    /// Where the chunk that took each stream past `max_buffer` starts (its
    /// text ends with that chunk), for `execFile`'s own cut ([`crate::exec_file`]).
    pub(crate) stdout_crossed_at: Option<usize>,
    pub(crate) stderr_crossed_at: Option<usize>,
}

/// A spawn that threw or failed: Node's `message`, and the error's `code`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpawnError {
    pub(crate) message: String,
    pub(crate) code: Option<String>,
}

/// A stream as `execFile` accumulates it: decoded chunks and their byte count.
#[derive(Default)]
struct Sink {
    decoder: Utf8Decoder,
    text: String,
    bytes: usize,
    crossed_at: Option<usize>,
}

impl Sink {
    /// `true` once past `max`.
    fn push(&mut self, chunk: &str, max: usize) -> bool {
        let before = self.bytes;
        self.bytes += chunk.len();
        self.text.push_str(chunk);
        // Only once: the run stops reading both streams at the first.
        if self.bytes > max {
            self.crossed_at = Some(before);
        }
        self.bytes > max
    }
    /// One `data` chunk; `true` once past `max`.
    fn write(&mut self, bytes: &[u8], max: usize) -> bool {
        let chunk = self.decoder.write(bytes);
        self.push(&chunk, max)
    }
    /// `end`: the decoder's tail is the last chunk.
    fn end(&mut self, max: usize) -> bool {
        let tail = self.decoder.end();
        self.push(tail, max)
    }
}

async fn read_some<R: AsyncRead + Unpin>(
    pipe: &mut Option<R>,
    buf: &mut [u8],
) -> std::io::Result<usize> {
    match pipe {
        Some(r) => r.read(buf).await,
        None => std::future::pending().await,
    }
}

/// `util.inspect(string)` as `ERR_INVALID_ARG_VALUE` prints it: a string
/// over 76 units (`breakLength` 80 less 4) is split after each `\n` into
/// quoted pieces joined with ` +\n  `, and the result is cut to 128 units
/// plus `...`.
pub fn node_inspect_string(s: &str) -> String {
    let units = s.encode_utf16().count();
    let inspected = if units > 76 {
        s.split_inclusive('\n')
            .map(str_escape)
            .collect::<Vec<_>>()
            .join(" +\n  ")
    } else {
        str_escape(s)
    };
    let mut out: Vec<u16> = inspected.encode_utf16().collect();
    if out.len() > 128 {
        out.truncate(128);
        out.extend("...".encode_utf16());
    }
    // A cut through a surrogate pair leaves JS a lone half; drop it.
    char::decode_utf16(out).filter_map(Result::ok).collect()
}

/// Node's `strEscape`: pick the quote (`'`, else `"` when the string has a
/// `'` and no `"`, else a backtick when it has no backtick or `${`), and
/// escape C0 / C1 controls, DEL, `\` and the chosen quote if it is `'`.
fn str_escape(s: &str) -> String {
    let quote = if s.contains('\'') {
        if !s.contains('"') {
            '"'
        } else if !s.contains('`') && !s.contains("${") {
            '`'
        } else {
            '\''
        }
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\'' if quote == '\'' => out.push_str("\\'"),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || (0x7f..0xa0).contains(&(c as u32)) => {
                out.push_str(&format!("\\x{:02X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `normalizeSpawnArguments`' NUL checks: `execFile` throws these.
fn validate_spawn(args: &[&str], cwd: Option<&Path>) -> Result<(), String> {
    for (i, a) in args.iter().enumerate() {
        if a.contains('\0') {
            return Err(format!(
                "The argument 'args[{i}]' must be a string without null bytes. Received {}",
                node_inspect_string(a)
            ));
        }
    }
    if let Some(cwd) = cwd {
        let cwd = cwd.to_string_lossy();
        if cwd.contains('\0') {
            return Err(format!(
                "The property 'options.cwd' must be a string, Uint8Array, or URL without null bytes. Received {}",
                node_inspect_string(&cwd)
            ));
        }
    }
    Ok(())
}

/// Node's message for a failed spawn: the errnos libuv reports after the
/// fact are `spawn <file> <CODE>`; `spawn()` throws the rest as `spawn <CODE>`.
pub(crate) fn spawn_message(file: &str, e: &std::io::Error) -> String {
    match claudius_agent::binary::node_error_code(e) {
        Some(code)
            if matches!(
                code.as_str(),
                "EACCES" | "EAGAIN" | "EMFILE" | "ENFILE" | "ENOENT"
            ) =>
        {
            format!("spawn {file} {code}")
        }
        Some(code) => format!("spawn {code}"),
        None => e.to_string(),
    }
}

#[cfg(unix)]
fn exit_of(status: std::process::ExitStatus) -> Exit {
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        (Some(c), _) => Exit::Code(c),
        // Node names the signal; one it has no name for leaves `exitCode`
        // at libuv's 0, so the run reads as a success.
        (None, Some(sig)) => match claudius_agent::signal_name(sig) {
            Some(name) => Exit::Signal(name),
            None => Exit::Code(0),
        },
        (None, None) => Exit::Code(0),
    }
}

#[cfg(not(unix))]
fn exit_of(status: std::process::ExitStatus) -> Exit {
    Exit::Code(status.code().unwrap_or(0))
}

/// `execFile(program, args, {cwd, maxBuffer, timeout, encoding: "utf8"})`
/// up to its `close` event. `Err` is what the call throws.
async fn run(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    input: Option<&str>,
    timeout: Duration,
    max_buffer: usize,
) -> Result<Run, String> {
    spawn_run_with(program, args, cwd, input, timeout, max_buffer, &[], &[])
        .await
        .map_err(|e| e.message)
}

/// [`run`] under `gitEnv()`: `{...process.env, ...GIT_ENV}` without
/// [`GIT_ENV_REMOVED`].
async fn run_git_env(
    args: &[&str],
    cwd: &Path,
    input: Option<&str>,
    timeout: Duration,
) -> Result<Run, String> {
    let own = reading::settings(args, cwd, timeout).await?;
    let own = own.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    let env: Vec<(&str, &str)> = GIT_ENV.iter().copied().chain(own).collect();
    spawn_run_with(
        "git",
        args,
        Some(cwd),
        input,
        timeout,
        MAX_BUFFER,
        &env,
        GIT_ENV_REMOVED,
    )
    .await
    .map_err(|e| e.message)
}

/// Settings for the commands that only read ([`git`]), in git's environment
/// so that their arguments and messages stay as they are. They read the work
/// tree as it is: no file monitor, no hooks, no filter the repository's own
/// config defines (the user's, like LFS, apply), and a repository is only
/// found through its `.git`. git 2.31 reads settings there.
mod reading {
    use super::*;

    const FIXED: [(&str, &str); 4] = [
        ("log.showSignature", "false"),
        ("core.fsmonitor", "false"),
        ("core.hooksPath", "/dev/null"),
        ("safe.bareRepository", "explicit"),
    ];

    /// The names and values `git config -z --show-scope --get-regexp` gave,
    /// as the filters to leave out.
    pub(super) fn own_filters(listed: &str) -> Vec<&str> {
        let mut names = Vec::new();
        let mut parts = listed.split('\0');
        while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
            if !matches!(scope, "local" | "worktree") {
                continue;
            }
            let key = entry.split('\n').next().unwrap_or_default();
            let name = key.strip_prefix("filter.").and_then(|k| k.rsplit_once('.'));
            if let Some((name, _)) = name
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
        names
    }

    pub(super) async fn settings(
        args: &[&str],
        cwd: &Path,
        timeout: Duration,
    ) -> Result<Vec<(String, String)>, String> {
        let files = match args.first() {
            Some(&("status" | "diff" | "diff-files" | "diff-index")) => true,
            Some(&("show" | "log")) => false,
            _ => return Ok(vec![]),
        };
        let mut set: Vec<(String, &str)> =
            FIXED.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
        let mut listed = String::new();
        if files {
            let ask = [
                "config",
                "-z",
                "--show-scope",
                "--includes",
                "--get-regexp",
                "^filter\\.",
            ];
            let run = spawn_run_with(
                "git",
                &ask,
                Some(cwd),
                None,
                timeout,
                MAX_BUFFER,
                GIT_ENV,
                GIT_ENV_REMOVED,
            )
            .await
            .map_err(|e| e.message)?;
            listed = run.stdout;
            // git names a filter by bytes, and these are text.
            if run.overflow || matches!(run.exit, Exit::Signal(_)) || listed.contains('\u{fffd}') {
                return Err("the filters in the repository's git config can't be read".to_owned());
            }
        }
        for name in own_filters(&listed) {
            for (key, value) in [
                ("clean", ""),
                ("smudge", ""),
                ("process", ""),
                ("required", "false"),
            ] {
                set.push((format!("filter.{name}.{key}"), value));
            }
        }
        // After the ones the environment has already.
        let had = std::env::var("GIT_CONFIG_COUNT").ok();
        let had = had.and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        let mut env = vec![("GIT_CONFIG_COUNT".to_owned(), (had + set.len()).to_string())];
        for (i, (key, value)) in set.into_iter().enumerate() {
            env.push((format!("GIT_CONFIG_KEY_{}", had + i), key));
            env.push((format!("GIT_CONFIG_VALUE_{}", had + i), value.to_owned()));
        }
        Ok(env)
    }
}

/// [`run`], with the thrown error's `code` too.
pub(crate) async fn spawn_run(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    input: Option<&str>,
    timeout: Duration,
    max_buffer: usize,
) -> Result<Run, SpawnError> {
    spawn_run_with(program, args, cwd, input, timeout, max_buffer, &[], &[]).await
}

/// [`spawn_run`] with `env: {...process.env, ...env}` (D09: `gh`, `glab`),
/// without `removed`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn spawn_run_with(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    input: Option<&str>,
    timeout: Duration,
    max_buffer: usize,
    env: &[(&str, &str)],
    removed: &[&str],
) -> Result<Run, SpawnError> {
    validate_spawn(args, cwd).map_err(|message| SpawnError {
        message,
        code: Some("ERR_INVALID_ARG_VALUE".into()),
    })?;
    let mut cmd = tokio::process::Command::new(crate::host_env::from_absolute_path(program));
    cmd.args(args).envs(env.iter().copied());
    for name in removed {
        cmd.env_remove(name);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Node passes an empty cwd as none: the child runs in the server's.
    if let Some(cwd) = cwd.filter(|c| !c.as_os_str().is_empty()) {
        cmd.current_dir(cwd);
    }
    let folder = cwd
        .filter(|c| !c.as_os_str().is_empty())
        .map(Path::to_path_buf);
    let program = program.to_owned();
    let input = input.map(str::to_owned);
    // Own task: a dropped caller doesn't stop git (Node keeps reading).
    let task = tokio::spawn(async move {
        let thrown = |e: std::io::Error| SpawnError {
            message: spawn_message(&program, &e),
            code: claudius_agent::binary::node_error_code(&e),
        };
        // `timeout` starts once the child runs, as Node's does, and it runs
        // only once it has entered its folder.
        if let Some(dir) = &folder {
            folder::ready_for_spawn(dir, folder::ANSWER.min(timeout))
                .await
                .map_err(thrown)?;
            folder::test_hang(dir);
        }
        let mut child = spawn_like_libuv(&mut cmd).map_err(thrown)?;
        let pid = child.id();
        let _working = pid.map(|pid| process_group::working_on(pid, false));
        let mut stdin = child.stdin.take();
        if let Some(text) = input
            && let Some(mut pipe) = stdin.take()
        {
            tokio::spawn(async move {
                let _ = pipe.write_all(text.as_bytes()).await;
                let _ = pipe.shutdown().await;
            });
        }
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let (mut out, mut err) = (Sink::default(), Sink::default());
        let (mut out_buf, mut err_buf) = (vec![0u8; READ_CHUNK], vec![0u8; READ_CHUNK]);
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        let mut status = None;
        let mut killed = false;
        let mut ending = Ending::default();
        let mut overflow = false;
        while stdout.is_some() || stderr.is_some() || status.is_none() {
            let mut kill = false;
            tokio::select! {
                r = read_some(&mut stdout, &mut out_buf), if stdout.is_some() => {
                    let over = match r {
                        Ok(n) if n > 0 => out.write(&out_buf[..n], max_buffer),
                        _ => {
                            stdout = None;
                            out.end(max_buffer)
                        }
                    };
                    overflow |= over;
                    kill |= over;
                }
                r = read_some(&mut stderr, &mut err_buf), if stderr.is_some() => {
                    let over = match r {
                        Ok(n) if n > 0 => err.write(&err_buf[..n], max_buffer),
                        _ => {
                            stderr = None;
                            err.end(max_buffer)
                        }
                    };
                    overflow |= over;
                    kill |= over;
                }
                s = child.wait(), if status.is_none() => {
                    status = Some(s);
                    // Node destroys stdin once the child exits.
                    drop(stdin.take());
                }
                _ = &mut deadline, if !killed => kill = true,
                () = ending.next_step(pid), if killed && status.is_none() => {
                    if ending.given_up() {
                        break;
                    }
                }
            }
            if kill && !killed {
                // `execFile`'s kill(): destroy both streams, then SIGTERM.
                killed = true;
                stdout = None;
                stderr = None;
                if status.is_none() {
                    terminate(&mut child, pid);
                    ending = Ending::asked();
                }
            }
        }
        let exit = match status {
            Some(Ok(s)) => exit_of(s),
            None => Exit::Signal("SIGKILL"),
            Some(Err(_)) => Exit::Code(0),
        };
        Ok(Run {
            stdout: out.text,
            stderr: err.text,
            exit,
            overflow,
            stdout_crossed_at: out.crossed_at,
            stderr_crossed_at: err.crossed_at,
        })
    });
    task.await.unwrap_or_else(|e| {
        Err(SpawnError {
            message: e.to_string(),
            code: None,
        })
    })
}

/// Where Node's spawn runs a file the kernel refuses with ENOEXEC (an
/// executable script without a shebang) through `/bin/sh`. Its libuv forks
/// and calls `execvp` on every Unix but Apple's (`uv__process_child_init` in
/// `deps/uv/src/unix/process.c`), and glibc's `execvp` hands such a file to
/// `/bin/sh` (`maybe_script_execute`, `posix/execvpe.c`). `std` spawns with
/// `posix_spawnp`, which since glibc 2.15 reports the ENOEXEC instead. On
/// Apple libuv uses `posix_spawn` and Node reports `spawn ENOEXEC`, where
/// Apple's `posix_spawnp` runs the file through `/bin/sh` (a listed
/// difference: `docker_golden`'s "no shebang").
const ENOEXEC_RUNS_EXECVP: bool = cfg!(all(unix, not(target_vendor = "apple")));

/// `cmd.spawn()`; after an ENOEXEC where libuv would have called `execvp`
/// ([`ENOEXEC_RUNS_EXECVP`]), spawned again as a fork whose child calls
/// `execvp` (a `pre_exec` hook keeps `std` off `posix_spawn`), so the libc
/// treats the file as Node's child would.
///
/// For every `Command` that ports a Node `spawn` / `spawnSync` /
/// `execFile` and has no `pre_exec` hook of its own (one with a hook is
/// already a fork + `execvp`): [`spawn_run_with`] (git, `exec_file`,
/// docker, gh…), the updater's [`crate::updater::git::spawn_streamed`],
/// the preview server's `bun install` and `next dev`, and the
/// customization build.
pub(crate) fn spawn_like_libuv(
    cmd: &mut tokio::process::Command,
) -> std::io::Result<tokio::process::Child> {
    crate::host_env::keep_server_env(cmd.as_std_mut());
    match cmd.spawn() {
        #[cfg(unix)]
        Err(e) if ENOEXEC_RUNS_EXECVP && e.raw_os_error() == Some(libc::ENOEXEC) => {
            claudius_agent::prepare_fork();
            // SAFETY: the hook does nothing in the child; it only makes the
            // spawn a fork + `execvp`.
            unsafe {
                cmd.pre_exec(|| Ok(()));
            }
            cmd.spawn()
        }
        r => r,
    }
}

/// What follows a SIGTERM that a program ignores. Not TS (GF1094): Node sends
/// that one signal and waits for as long as the program runs.
#[derive(Default)]
struct Ending {
    asked: Option<tokio::time::Instant>,
    forced: bool,
    given_up: bool,
}

impl Ending {
    /// From the SIGTERM to the SIGKILL.
    const GRACE: Duration = Duration::from_millis(1500);
    /// From the SIGKILL to an answer without the program's exit: one held in
    /// a system call doesn't even end then.
    const LAST: Duration = Duration::from_millis(400);

    /// The SIGTERM was sent just now.
    fn asked() -> Ending {
        Ending {
            asked: Some(tokio::time::Instant::now()),
            ..Ending::default()
        }
    }

    /// Waits for the next step and takes it: SIGKILL, then
    /// [`Self::given_up`]. Cancel safe. `pid` is a child nobody waited for yet.
    async fn next_step(&mut self, pid: Option<u32>) {
        let asked = *self.asked.get_or_insert_with(tokio::time::Instant::now);
        if !self.forced {
            tokio::time::sleep_until(asked + Self::GRACE).await;
            self.forced = true;
            // Elsewhere the first signal was final already.
            #[cfg(unix)]
            if let Some(pid) = pid {
                // SAFETY: plain kill(2) on our own unreaped child.
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
            }
            #[cfg(not(unix))]
            let _ = pid;
        } else {
            tokio::time::sleep_until(asked + Self::GRACE + Self::LAST).await;
            self.given_up = true;
        }
    }

    fn given_up(&self) -> bool {
        self.given_up
    }
}

/// `child.kill("SIGTERM")`.
#[cfg(unix)]
fn terminate(_child: &mut tokio::process::Child, pid: Option<u32>) {
    if let Some(pid) = pid {
        // SAFETY: plain kill(2) on our own unreaped child.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }
}

#[cfg(not(unix))]
fn terminate(child: &mut tokio::process::Child, _pid: Option<u32>) {
    let _ = child.start_kill();
}

/// TS `git(args, cwd, opts)`: under [`GIT_ENV`] without
/// [`GIT_ENV_REMOVED`]; resolves on exit 0; otherwise a [`GitFailure`]
/// carrying both streams.
pub async fn git(args: &[&str], cwd: &Path, opts: GitOpts<'_>) -> Result<GitOutput, ExecError> {
    let timeout = Duration::from_millis(opts.timeout_ms.unwrap_or(TIMEOUT_MS));
    let run = run_git_env(args, cwd, opts.input, timeout)
        .await
        .map_err(ExecError::Thrown)?;
    failure_of(args, run)
}

/// [`git`] for a command that changes the work tree in steps (a commit with
/// its hooks, a pull, merge, rebase, switch).
///
/// Not TS (GF1109): it runs in a session of its own, reads its input from a
/// file and writes to files. So it finishes also when the server ends, or its
/// terminal or process group gets a signal, where a pipe nobody reads or that
/// signal used to stop it half way. It has no terminal to ask in, and its
/// hooks read an empty input. A signing program that waits is seen, and
/// stopped after [`signing::LIMIT`] (GF998).
async fn git_to_the_end(
    args: &[&str],
    cwd: &Path,
    opts: GitOpts<'_>,
) -> Result<GitOutput, ExecError> {
    #[cfg(unix)]
    {
        validate_spawn(args, Some(cwd)).map_err(ExecError::Thrown)?;
        let timeout = Duration::from_millis(opts.timeout_ms.unwrap_or(TIMEOUT_MS));
        let run = detached::run(args, cwd, opts.input, timeout)
            .await
            .map_err(ExecError::Thrown)?;
        failure_of(args, run)
    }
    #[cfg(not(unix))]
    git(args, cwd, opts).await
}

#[cfg(unix)]
mod detached {
    use std::io::{Read as _, Seek as _, Write as _};

    use super::*;

    pub(super) async fn run(
        args: &[&str],
        cwd: &Path,
        input: Option<&str>,
        timeout: Duration,
    ) -> Result<Run, String> {
        let thrown = |e: std::io::Error| spawn_message("git", &e);
        let (mut out, mut err) = (
            tempfile::tempfile().map_err(thrown)?,
            tempfile::tempfile().map_err(thrown)?,
        );
        let git = crate::host_env::from_absolute_path("git");
        let mut cmd = tokio::process::Command::new(git);
        cmd.args(args).envs(GIT_ENV.iter().copied());
        for name in GIT_ENV_REMOVED {
            cmd.env_remove(name);
        }
        crate::host_env::keep_server_env(cmd.as_std_mut());
        let watch = signing::Watch::new(&mut cmd);
        cmd.stdin(match input {
            Some(text) => {
                let mut file = tempfile::tempfile().map_err(thrown)?;
                file.write_all(text.as_bytes())
                    .and_then(|()| file.rewind())
                    .map_err(thrown)?;
                Stdio::from(file)
            }
            None => Stdio::null(),
        })
        .stdout(out.try_clone().map_err(thrown)?)
        .stderr(err.try_clone().map_err(thrown)?);
        let folder = (!cwd.as_os_str().is_empty()).then(|| cwd.to_path_buf());
        if let Some(dir) = &folder {
            cmd.current_dir(dir);
        }
        // SAFETY: setsid and signal are async-signal-safe and touch no Rust
        // state.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                // For the quit's (`process_group::end_work`), also when this
                // process was started with it ignored.
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                Ok(())
            });
        }
        // Own task: a dropped caller doesn't stop the wait.
        let task = tokio::spawn(async move {
            if let Some(dir) = &folder {
                folder::ready_for_spawn(dir, folder::ANSWER.min(timeout))
                    .await
                    .map_err(thrown)?;
                folder::test_hang(dir);
            }
            if process_group::work_is_over() {
                return Err("Claudius is quitting".into());
            }
            claudius_agent::prepare_fork();
            let mut child = cmd.spawn().map_err(thrown)?;
            drop(cmd);
            let pid = child.id();
            let _working = pid.map(|pid| process_group::working_on(pid, true));
            let deadline = tokio::time::sleep(timeout);
            tokio::pin!(deadline);
            let mut killed = false;
            let mut ending = Ending::default();
            let mut note = None;
            let status = loop {
                tokio::select! {
                    s = child.wait() => break Some(s),
                    // git alone: a hook that it was running still ends by
                    // itself, and puts back what it had set aside.
                    _ = &mut deadline, if !killed => {
                        killed = true;
                        terminate(&mut child, pid);
                        ending = Ending::asked();
                    }
                    // Only the signing program runs then, not a hook.
                    why = watch.stopped(folder.as_deref()), if !killed => {
                        killed = true;
                        note = Some(why);
                        if let Some(pid) = pid {
                            // SAFETY: plain kill(2) on the group of our own
                            // unreaped child.
                            unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGTERM) };
                        }
                        ending = Ending::asked();
                    }
                    () = ending.next_step(pid), if killed => {
                        if ending.given_up() {
                            break None;
                        }
                    }
                }
            };
            watch.done(folder.as_deref());
            let read = |file: &mut std::fs::File| {
                let mut bytes = vec![];
                let _ = file.rewind();
                let _ = file.take(MAX_BUFFER as u64).read_to_end(&mut bytes);
                String::from_utf8_lossy(&bytes).into_owned()
            };
            let (stdout, mut stderr) = (read(&mut out), read(&mut err));
            if let Some(note) = note {
                stderr = format!("{note}\n{stderr}");
            }
            Ok(Run {
                stdout,
                stderr,
                exit: match status {
                    Some(Ok(s)) => exit_of(s),
                    None => Exit::Signal("SIGKILL"),
                    Some(Err(_)) => Exit::Code(0),
                },
                overflow: false,
                stdout_crossed_at: None,
                stderr_crossed_at: None,
            })
        });
        task.await.unwrap_or_else(|e| Err(e.to_string()))
    }
}

/// A commit, merge or rebase that waits for its signing program (GF998),
/// which may ask for a passphrase in a place nobody sees. git's trace says
/// when it starts and ends that program.
pub mod signing {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    use std::time::Instant;

    use super::*;

    /// How long a signing program may take before the run is stopped.
    pub const LIMIT: Duration = Duration::from_secs(120);
    /// From when on the status says that one is waited for.
    const SHOWN_AFTER: Duration = Duration::from_secs(2);
    const LOOK: Duration = Duration::from_millis(500);
    const TRACE: &str = "GIT_TRACE2_EVENT";

    struct Waiting {
        program: String,
        since: Instant,
        cancelled: bool,
    }

    /// By the repository's root, as [`get_repo_root`] writes it.
    static WAITING: LazyLock<Mutex<HashMap<PathBuf, Waiting>>> = LazyLock::new(Default::default);

    fn table() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Waiting>> {
        WAITING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The program the repository at `root` waits for.
    pub fn waiting(root: &str) -> Option<String> {
        let table = table();
        let w = table.get(Path::new(root))?;
        (w.since.elapsed() >= SHOWN_AFTER).then(|| w.program.clone())
    }

    /// Stops a run that waits for its signing program; `false` when none
    /// does (a hook is never stopped half way).
    pub async fn cancel(cwd: &str) -> bool {
        let Some(root) = get_repo_root(cwd).await else {
            return false;
        };
        match table().get_mut(Path::new(&root)) {
            Some(w) => {
                w.cancelled = true;
                true
            }
            None => false,
        }
    }

    /// The signing program that is running, by git's trace: a started child
    /// that signs and hasn't exited.
    pub(super) fn running(trace: &str) -> Option<String> {
        let mut open: Vec<((String, i64), String)> = vec![];
        for line in trace.lines() {
            let Ok(e) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let key = (
                e["sid"].as_str().unwrap_or_default().to_owned(),
                e["child_id"].as_i64().unwrap_or(-1),
            );
            match e["event"].as_str() {
                Some("child_start") => {
                    let argv: Vec<&str> = e["argv"]
                        .as_array()
                        .map(|a| a.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    let signs =
                        argv.contains(&"-bsau") || argv.windows(2).any(|w| w == ["-Y", "sign"]);
                    if let (true, Some(program)) = (signs, argv.first()) {
                        let name = program.rsplit('/').next().unwrap_or(program);
                        open.push((key, name.to_owned()));
                    }
                }
                Some("child_exit") => open.retain(|(k, _)| *k != key),
                _ => {}
            }
        }
        open.pop().map(|(_, program)| program)
    }

    /// The trace of one run, in a folder that goes with it. `None`: the user
    /// has a trace of their own, or there is no room for one.
    #[cfg(unix)]
    pub(super) struct Watch(Option<tempfile::TempDir>);

    #[cfg(unix)]
    impl Watch {
        pub(super) fn new(cmd: &mut tokio::process::Command) -> Watch {
            if std::env::var_os(TRACE).is_some() {
                return Watch(None);
            }
            let dir = tempfile::Builder::new()
                .prefix("claudius-git-")
                .tempdir()
                .ok();
            if let Some(dir) = &dir {
                cmd.env(TRACE, dir.path().join("trace"));
            }
            Watch(dir)
        }

        /// Returns once the run is to be stopped, with the reason.
        pub(super) async fn stopped(&self, root: Option<&Path>) -> String {
            let (Some(dir), Some(root)) = (&self.0, root) else {
                return std::future::pending().await;
            };
            let trace = dir.path().join("trace");
            let mut seen = 0;
            loop {
                tokio::time::sleep(LOOK).await;
                let len = std::fs::metadata(&trace).map_or(0, |m| m.len());
                if len != seen {
                    seen = len;
                    let bytes = std::fs::read(&trace).unwrap_or_default();
                    let now = running(&String::from_utf8_lossy(&bytes));
                    let mut table = table();
                    match now {
                        None => {
                            table.remove(root);
                        }
                        Some(program) => {
                            table.entry(root.to_path_buf()).or_insert(Waiting {
                                program,
                                since: Instant::now(),
                                cancelled: false,
                            });
                        }
                    }
                }
                let table = table();
                let Some(w) = table.get(root) else { continue };
                let program = &w.program;
                if w.cancelled {
                    return format!("Stopped while waiting for the signing program ({program}).");
                }
                if w.since.elapsed() >= LIMIT {
                    return format!(
                        "Stopped after waiting {} seconds for the signing program ({program}). It may be asking for a passphrase where you can't see it. Sign something in a terminal once, so that it is remembered, and try again.",
                        LIMIT.as_secs()
                    );
                }
            }
        }

        pub(super) fn done(&self, root: Option<&Path>) {
            if let (Some(_), Some(root)) = (&self.0, root) {
                table().remove(root);
            }
        }
    }
}

fn failure_of(args: &[&str], run: Run) -> Result<GitOutput, ExecError> {
    let Run {
        stdout,
        stderr,
        exit,
        ..
    } = run;
    let (reason, exit_code) = match exit {
        Exit::Code(0) => return Ok(GitOutput { stdout, stderr }),
        Exit::Code(c) => (format!("exited {c}"), c),
        Exit::Signal(s) => (format!("killed by {s}"), -1),
    };
    let combined = format!("{stdout}{stderr}");
    let combined = js::trim(&combined);
    let verb = args.first().copied().unwrap_or("undefined");
    let message = if combined.is_empty() {
        format!("git {verb} {reason}")
    } else {
        format!("git {verb} {reason}: {combined}")
    };
    Err(ExecError::Failure(GitFailure {
        message,
        exit_code,
        stdout,
        stderr,
    }))
}

/// `execFileP("git", args, …)`: the stdout of a run that exited 0 without
/// tripping `maxBuffer`; `None` for every other outcome. No [`GIT_ENV`]: the
/// TS probes pass no `env`.
async fn exec_file_ok(args: &[&str], cwd: Option<&Path>, timeout_ms: u64) -> Option<String> {
    let run = run(
        "git",
        args,
        cwd,
        None,
        Duration::from_millis(timeout_ms),
        EXEC_FILE_MAX_BUFFER,
    )
    .await
    .ok()?;
    (!run.overflow && run.exit == Exit::Code(0)).then_some(run.stdout)
}

/// `isGitInstalled`: `git --version` in the server's cwd, within 1.5 s.
pub async fn is_git_installed() -> bool {
    exec_file_ok(&["--version"], None, INSTALLED_TIMEOUT_MS)
        .await
        .is_some()
}

/// `getRepoRoot`: `git rev-parse --show-toplevel`, trimmed (JS `trim`, so a
/// top level that ends in whitespace comes back without it); `None` outside
/// a work tree or on any failure.
pub async fn get_repo_root(cwd: &str) -> Option<String> {
    let out = exec_file_ok(
        &["rev-parse", "--show-toplevel"],
        Some(Path::new(cwd)),
        TIMEOUT_MS,
    )
    .await?;
    let root = js::trim(&out);
    (!root.is_empty()).then(|| root.to_owned())
}

/// `GitFileChange`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitFileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub index: String,
    pub worktree: String,
    pub untracked: bool,
}

impl GitFileChange {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("path".into(), json!(self.path));
        if let Some(p) = &self.old_path {
            o.insert("oldPath".into(), json!(p));
        }
        o.insert("index".into(), json!(self.index));
        o.insert("worktree".into(), json!(self.worktree));
        o.insert("untracked".into(), json!(self.untracked));
        Value::Object(o)
    }
}

/// `GitStatus` for a work tree (`isRepo: true`).
#[derive(Clone, Debug, PartialEq)]
pub struct GitStatus {
    pub repo_root: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub ahead: Option<f64>,
    pub behind: Option<f64>,
    /// Not TS (GF729): the merge or rebase that is still open.
    pub operation: Option<Operation>,
    /// Not TS (GF696): the folder that was asked about, under `repo_root`
    /// with a `/` at its end; empty at the root. `files` count from the root.
    pub prefix: String,
    /// Not TS (GF712): the listed paths that are submodules.
    pub submodules: Vec<String>,
    /// Not TS (GF697): where Push sends the branch, when there is more than
    /// one remote.
    pub push_remote: Option<String>,
    /// Not TS (GF998): the signing program a commit, merge or rebase has been
    /// waiting for.
    pub signing: Option<String>,
    pub files: Vec<GitFileChange>,
}

impl GitStatus {
    /// In TS key order; `undefined` fields are left out, and so are those
    /// TS doesn't have when there is nothing to say.
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("isRepo".into(), json!(true));
        o.insert("repoRoot".into(), json!(self.repo_root));
        if let Some(b) = &self.branch {
            o.insert("branch".into(), json!(b));
        }
        if let Some(h) = &self.head {
            o.insert("head".into(), json!(h));
        }
        if let Some(a) = self.ahead {
            o.insert("ahead".into(), js_num(a));
        }
        if let Some(b) = self.behind {
            o.insert("behind".into(), js_num(b));
        }
        if let Some(op) = self.operation {
            o.insert("operation".into(), json!(op.as_str()));
        }
        if !self.prefix.is_empty() {
            o.insert("prefix".into(), json!(self.prefix));
        }
        if !self.submodules.is_empty() {
            o.insert("submodules".into(), json!(self.submodules));
        }
        if let Some(remote) = &self.push_remote {
            o.insert("pushRemote".into(), json!(remote));
        }
        if let Some(program) = &self.signing {
            o.insert("signing".into(), json!(program));
        }
        o.insert(
            "files".into(),
            Value::Array(self.files.iter().map(GitFileChange::to_json).collect()),
        );
        Value::Object(o)
    }
}

/// What git left open until it is continued or aborted (GF729).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Am,
}

impl Operation {
    /// Its git command, which takes `--continue` and `--abort`.
    pub fn as_str(self) -> &'static str {
        match self {
            Operation::Merge => "merge",
            Operation::Rebase => "rebase",
            Operation::CherryPick => "cherry-pick",
            Operation::Revert => "revert",
            Operation::Am => "am",
        }
    }
}

/// The work tree's own git dir: `<root>/.git`, or the one that file names (a
/// linked worktree, a submodule).
fn git_dir(root: &str) -> Option<PathBuf> {
    let dot = Path::new(root).join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let dir = text.strip_prefix("gitdir:")?.trim();
    Some(Path::new(root).join(dir))
}

/// The merge, rebase, cherry-pick, revert or `am` that is open in the work
/// tree at `root`, from the files git keeps while it is. A rebase first: it
/// has a `CHERRY_PICK_HEAD` too while it is stopped.
pub fn operation_in_progress(root: &str) -> Option<Operation> {
    let dir = git_dir(root)?;
    let has = |name: &str| dir.join(name).exists();
    if has("rebase-merge") {
        Some(Operation::Rebase)
    } else if has("rebase-apply") {
        Some(if has("rebase-apply/applying") {
            Operation::Am
        } else {
            Operation::Rebase
        })
    } else if has("MERGE_HEAD") {
        Some(Operation::Merge)
    } else if has("CHERRY_PICK_HEAD") {
        Some(Operation::CherryPick)
    } else if has("REVERT_HEAD") {
        Some(Operation::Revert)
    } else {
        None
    }
}

/// `cwd` under the repository's top folder, as `rev-parse --show-prefix`
/// writes it (`app/`). git runs only when `cwd` isn't the top itself.
async fn prefix_of(cwd: &str, root: &str) -> String {
    let real = |p: &str| std::fs::canonicalize(p).ok();
    if cwd == root || cwd.is_empty() || real(cwd) == real(root) {
        return String::new();
    }
    git(
        &["rev-parse", "--show-prefix"],
        Path::new(cwd),
        GitOpts::default(),
    )
    .await
    .map(|o| o.stdout.trim_end_matches(['\n', '\r']).to_owned())
    .unwrap_or_default()
}

/// Whether a listed change is a submodule: a tracked path with a folder at
/// it. (git lists a file whose place a folder took as deleted.)
fn is_submodule(root: &str, f: &GitFileChange) -> bool {
    !f.untracked
        && f.worktree != "D"
        && !(f.index == "D" && f.worktree == " ")
        && std::fs::symlink_metadata(Path::new(root).join(&f.path)).is_ok_and(|m| m.is_dir())
}

/// Whether the repository's own config names more than one remote: only then
/// is it worth a git run to say which one Push uses.
fn has_several_remotes(root: &str) -> bool {
    let Some(dir) = git_dir(root) else {
        return false;
    };
    // A linked worktree's git dir names the shared one.
    let common = match std::fs::read_to_string(dir.join("commondir")) {
        Ok(c) => dir.join(c.trim()),
        Err(_) => dir,
    };
    std::fs::read_to_string(common.join("config"))
        .is_ok_and(|c| c.matches("[remote \"").count() > 1)
}

/// `parsePorcelainV1Z`: NUL-terminated `XY <path>` records; a rename or
/// copy in either column takes the next record as its `oldPath`. Records
/// under 4 UTF-16 units are skipped. The status letters and the path are
/// taken by character: git writes three ASCII characters before the path.
pub fn parse_porcelain_v1_z(buf: &str) -> Vec<GitFileChange> {
    let mut out = vec![];
    if buf.is_empty() {
        return out;
    }
    let parts: Vec<&str> = buf.split('\0').collect();
    let mut i = 0;
    while i < parts.len() {
        let rec = parts[i];
        if rec.encode_utf16().count() < 4 {
            i += 1;
            continue;
        }
        let mut chars = rec.chars();
        let index = chars.next().unwrap_or_default().to_string();
        let worktree = chars.next().unwrap_or_default().to_string();
        chars.next();
        let path = chars.as_str().to_owned();
        let mut old_path = None;
        if ["R", "C"].contains(&index.as_str()) || ["R", "C"].contains(&worktree.as_str()) {
            i += 1;
            old_path = parts.get(i).map(|p| (*p).to_owned());
        }
        out.push(GitFileChange {
            path,
            old_path,
            untracked: index == "?" && worktree == "?",
            index,
            worktree,
        });
        i += 1;
    }
    out
}

/// What `parseBranchHeader` reads off the `## …` record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BranchHeader {
    pub branch: Option<String>,
    pub ahead: Option<f64>,
    pub behind: Option<f64>,
}

/// JS `.`: anything but a line terminator.
fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `/<word> (\d+)/` on `s`: the first `<word> ` followed by ASCII digits.
fn count_after(s: &str, word: &str) -> Option<f64> {
    s.match_indices(word).find_map(|(at, w)| {
        let rest = &s[at + w.len()..];
        let n = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        (n > 0).then(|| js::to_number(&rest[..n]))
    })
}

/// `parseBranchHeader`: the porcelain `## …` record.
///   `## main...origin/main [ahead 1, behind 2]`, `## main`,
///   `## HEAD (no branch)`, `## No commits yet on main`.
/// Its regexes are spelled out by hand: `^No commits yet on (.+)$` and
/// `^([^.\s[]+)(?:\.{3}\S+)?(?:\s+\[([^\]]+)\])?\s*$`, `\s` being JS
/// whitespace. So, as in TS, a branch whose name has a `.` in it (`v1.2`)
/// or JS whitespace (NBSP) matches nothing and reads as detached.
pub fn parse_branch_header(line: &str) -> BranchHeader {
    let none = BranchHeader::default();
    let Some(body) = line.strip_prefix("## ") else {
        return none;
    };
    if body.starts_with("HEAD (no branch)") {
        return none;
    }
    if let Some(name) = body.strip_prefix("No commits yet on ")
        && !name.is_empty()
        && !name.contains(is_line_terminator)
    {
        return BranchHeader {
            branch: Some(name.to_owned()),
            ..none
        };
    }
    let ws = js::is_whitespace;
    // `([^.\s[]+)`: it can't give characters back, nothing after it starts with one.
    let end = body
        .find(|c: char| c == '.' || c == '[' || ws(c))
        .unwrap_or(body.len());
    if end == 0 {
        return none;
    }
    let branch = &body[..end];
    let mut rest = &body[end..];
    // `(?:\.{3}\S+)?`: if it can't match, the `.` it leaves fails the rest.
    if let Some(up) = rest.strip_prefix("...") {
        let n = up.find(ws).unwrap_or(up.len());
        if n == 0 {
            return none;
        }
        rest = &up[n..];
    }
    // `(?:\s+\[([^\]]+)\])?\s*$`
    let tracking = if rest.chars().all(ws) {
        None
    } else {
        let after_ws = rest.trim_start_matches(ws);
        if after_ws.len() == rest.len() {
            return none;
        }
        let Some(inner) = after_ws.strip_prefix('[') else {
            return none;
        };
        let Some(close) = inner.find(']') else {
            return none;
        };
        if close == 0 || !inner[close + 1..].chars().all(ws) {
            return none;
        }
        Some(&inner[..close])
    };
    BranchHeader {
        branch: Some(branch.to_owned()),
        ahead: tracking.and_then(|t| count_after(t, "ahead ")),
        behind: tracking.and_then(|t| count_after(t, "behind ")),
    }
}

/// `getStatus`: `git status --porcelain=v1 -b -uall -z` at the repo root,
/// plus `rev-parse --short HEAD` when the header names no branch.
pub async fn get_status(cwd: &str) -> Result<GitStatus, GitError> {
    // The TS asks `git --version` first, on each poll (GP41).
    let Some(root) = get_repo_root(cwd).await else {
        if !is_git_installed().await {
            return Err(GitError::new(
                GitErrorCode::GitMissing,
                "git is not installed or not on PATH",
            ));
        }
        return Err(GitError::new(
            GitErrorCode::NotARepo,
            "workspace is not inside a git repository",
        ));
    };
    let porcelain = git(
        &["status", "--porcelain=v1", "-b", "-uall", "-z"],
        Path::new(&root),
        GitOpts::default(),
    )
    .await
    .map_err(|e| GitError::failed(e.message()))?
    .stdout;
    // The `## …` header is the first NUL-terminated record.
    let (header, records) = porcelain.split_once('\0').unwrap_or((&porcelain, ""));
    let BranchHeader {
        branch,
        ahead,
        behind,
    } = parse_branch_header(header);
    let mut head = None;
    if branch.is_none() {
        // An empty repo has no HEAD to name; leave it out.
        if let Ok(out) = git(
            &["rev-parse", "--short", "HEAD"],
            Path::new(&root),
            GitOpts::default(),
        )
        .await
        {
            head = Some(js::trim(&out.stdout).to_owned());
        }
    }
    let files = parse_porcelain_v1_z(records);
    let push_remote = match &branch {
        Some(b) if has_several_remotes(&root) => PushConfig::read(&root)
            .await
            .push_remote(b)
            .ok()
            .map(str::to_owned),
        _ => None,
    };
    Ok(GitStatus {
        operation: operation_in_progress(&root),
        prefix: prefix_of(cwd, &root).await,
        submodules: files
            .iter()
            .filter(|f| is_submodule(&root, f))
            .map(|f| f.path.clone())
            .collect(),
        push_remote,
        signing: signing::waiting(&root),
        repo_root: root,
        branch,
        head,
        ahead,
        behind,
        files,
    })
}

/// `DiffMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffMode {
    /// index → working tree
    Worktree,
    /// HEAD → index
    Staged,
    /// `/dev/null` → the file
    Untracked,
}

impl DiffMode {
    pub const ALL: [DiffMode; 3] = [DiffMode::Worktree, DiffMode::Staged, DiffMode::Untracked];

    pub fn as_str(self) -> &'static str {
        match self {
            DiffMode::Worktree => "worktree",
            DiffMode::Staged => "staged",
            DiffMode::Untracked => "untracked",
        }
    }
    pub fn parse(s: &str) -> Option<DiffMode> {
        DiffMode::ALL.into_iter().find(|m| m.as_str() == s)
    }
}

/// `{ diff, binary }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diff {
    pub diff: String,
    pub binary: bool,
}

impl Diff {
    fn of(diff: String) -> Diff {
        Diff {
            binary: has_binary_line(&diff),
            diff,
        }
    }
    pub fn to_json(&self) -> Value {
        json!({"diff": self.diff, "binary": self.binary})
    }
}

/// `/^Binary files /m`: at the start or after any JS line terminator
/// (`\r` and U+2028 / U+2029 too).
pub fn has_binary_line(s: &str) -> bool {
    s.match_indices("Binary files ")
        .any(|(at, _)| at == 0 || s[..at].ends_with(is_line_terminator))
}

/// `getDiff`: `git diff --cached --no-color --no-textconv -- <path>` for
/// `staged`; for `worktree` the plumbing `git diff-files -p --no-color
/// --no-textconv -- <path>` (the same unified diff, "Binary files … differ"
/// included, and a stat-only-dirty file is skipped too, but it never writes
/// the index: CC 2.1.314; being plumbing, it runs no `diff.external` and
/// finds no renames, so a moved file reads as a deletion and an addition);
/// for `untracked` a `--no-index` diff against `/dev/null`. The path is
/// never an option; git's pathspec magic and globs still apply, and as in
/// TS, `--no-index` reads a path outside the repository too.
pub async fn get_diff(cwd: &str, path: &str, mode: DiffMode) -> Result<Diff, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(GitError::new(
            GitErrorCode::NotARepo,
            "not a git repository",
        ));
    };
    if mode == DiffMode::Untracked {
        return diff_no_index(&root, path).await.map_err(GitError::failed);
    }
    let path = literal_pathspec(path);
    let args: &[&str] = if mode == DiffMode::Staged {
        &[
            "diff",
            "--cached",
            "--no-color",
            "--no-textconv",
            "--no-ext-diff",
            "--",
            &path,
        ]
    } else {
        &[
            "diff-files",
            "-p",
            "--no-color",
            "--no-textconv",
            "--no-ext-diff",
            "--",
            &path,
        ]
    };
    match git(args, Path::new(&root), GitOpts::default()).await {
        Ok(out) => Ok(Diff::of(out.stdout)),
        Err(e) => Err(GitError::failed(e.message())),
    }
}

/// `diffNoIndex`: under `gitEnv()` too ([`GIT_ENV`], [`GIT_ENV_REMOVED`]). Exit 1 ("they differ", and also
/// "could not access") is a success like 0; any other exit rejects with
/// stderr, or `git diff --no-index exited <code>` (`null` when a signal
/// killed it).
pub async fn diff_no_index(root: &str, path: &str) -> Result<Diff, String> {
    let args = [
        "diff",
        "--no-index",
        "--no-color",
        "--no-textconv",
        "--no-ext-diff",
        "--",
        "/dev/null",
        path,
    ];
    let run = run_git_env(
        &args,
        Path::new(root),
        None,
        Duration::from_millis(TIMEOUT_MS),
    )
    .await?;
    match run.exit {
        Exit::Code(0 | 1) => Ok(Diff::of(run.stdout)),
        exit => {
            let stderr = js::trim(&run.stderr);
            if !stderr.is_empty() {
                return Err(stderr.to_owned());
            }
            Err(match exit {
                Exit::Code(c) => format!("git diff --no-index exited {c}"),
                Exit::Signal(_) => "git diff --no-index exited null".to_owned(),
            })
        }
    }
}

/// `gitShow`'s "no blob at that revision" test,
/// `/exists on disk, but not in|does not exist|fatal: path/i`.
pub fn is_missing_blob(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    [
        "exists on disk, but not in",
        "does not exist",
        "fatal: path",
    ]
    .iter()
    .any(|n| m.contains(n))
}

/// `gitShow`: `git show <rev>:<path>` (`rev = ""` is the index). A blob the
/// revision doesn't have reads as `""`.
///
/// Not TS: a `rev` starting with `-` is refused instead of reaching git as
/// an option, with git's unknown-option failure (what TS returns for most
/// such refs; the ones git takes as options, like `--output=…`, differ).
pub async fn git_show(cwd: &str, rev: &str, path: &str) -> Result<String, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(GitError::new(
            GitErrorCode::NotARepo,
            "not a git repository",
        ));
    };
    let spec = format!("{rev}:{path}");
    let result = if spec.starts_with('-') {
        Err(format!(
            "git show exited 128: fatal: unrecognized argument: {spec}"
        ))
    } else {
        git(&["show", &spec], Path::new(&root), GitOpts::default())
            .await
            .map(|o| o.stdout)
            .map_err(|e| e.message().to_owned())
    };
    match result {
        Ok(content) => Ok(content),
        Err(m) if is_missing_blob(&m) => Ok(String::new()),
        Err(m) => Err(GitError::failed(m)),
    }
}

// ------------------------------ branches (D07) ------------------------------

/// `isValidRefName`: what every branch name or ref passes before it reaches
/// git. A leading `-` (an option to git), more than 255 UTF-16 units, JS
/// whitespace or one of `~ ^ : ? * [ \`, `..` or `@{`, and a trailing `/` or
/// `.lock` are refused. Other control characters, NUL included, and a NEL
/// pass (git, or `execFile`'s NUL check, refuses them later).
pub fn is_valid_ref_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.encode_utf16().count() <= 255
        && !name
            .chars()
            .any(|c| js::is_whitespace(c) || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
        && !name.contains("..")
        && !name.contains("@{")
        && !name.ends_with('/')
        && !name.ends_with(".lock")
}

/// The `catch` of the branch commands: a git failure's output (stdout +
/// stderr, trimmed), or its `git <verb> …` message when there was none;
/// a throw's message.
fn failure_text(e: ExecError) -> String {
    match e {
        ExecError::Failure(f) => {
            let output = f.output();
            if output.is_empty() { f.message } else { output }
        }
        ExecError::Thrown(m) => m,
    }
}

/// `{ code: "not-a-repo", message: "not a git repository" }`.
fn not_a_repo() -> GitError {
    GitError::new(GitErrorCode::NotARepo, "not a git repository")
}

/// A successful run's `(stdout + stderr).trim()`.
fn combined(out: &GitOutput) -> String {
    js::trim(&format!("{}{}", out.stdout, out.stderr)).to_owned()
}

/// `git(args, root)` for the branch commands: the combined output, or the
/// failure's text.
async fn run_branch_command(
    args: &[&str],
    root: &str,
    opts: GitOpts<'_>,
) -> Result<String, GitError> {
    git(args, Path::new(root), opts)
        .await
        .map(|o| combined(&o))
        .map_err(|e| GitError::failed(failure_text(e)))
}

/// `GitBranch.kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchKind {
    Local,
    Remote,
}

impl BranchKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BranchKind::Local => "local",
            BranchKind::Remote => "remote",
        }
    }
}

/// `GitBranch`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitBranch {
    /// `%(refname:short)`: `main`, `origin/main`, or `heads/x` when the
    /// short name is ambiguous.
    pub name: String,
    pub kind: BranchKind,
    pub sha: String,
    /// `upstream || undefined`.
    pub upstream: Option<String>,
    pub committer_date: String,
    pub current: bool,
}

impl GitBranch {
    /// In TS key order; no `upstream` key without one.
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("name".into(), json!(self.name));
        o.insert("kind".into(), json!(self.kind.as_str()));
        o.insert("sha".into(), json!(self.sha));
        if let Some(u) = &self.upstream {
            o.insert("upstream".into(), json!(u));
        }
        o.insert("committerDate".into(), json!(self.committer_date));
        o.insert("current".into(), json!(self.current));
        Value::Object(o)
    }
}

/// `listBranches`' for-each-ref format: six `%00`-separated fields.
const BRANCH_FORMAT: &str = "--format=%(refname)%00%(refname:short)%00%(objectname:short)%00%(upstream:short)%00%(committerdate:iso8601)%00%(HEAD)";

/// `listBranches`' parse of the for-each-ref lines: `\n`-separated (a `\r`
/// stays in the line), each split on NUL into refname, short name, sha,
/// upstream, date and the HEAD flag; a missing field reads as `""`. A line
/// without a refname or a short name is skipped, and so is a remote whose
/// short name is `<one segment>/HEAD` (git shortens `refs/remotes/o/HEAD`
/// to `o`, which stays).
pub fn parse_branch_list(stdout: &str) -> Vec<GitBranch> {
    let mut out = vec![];
    for line in stdout.split('\n') {
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split('\0');
        let mut next = || fields.next().unwrap_or("");
        let (refname, name, sha, upstream, date, head) =
            (next(), next(), next(), next(), next(), next());
        if refname.is_empty() || name.is_empty() {
            continue;
        }
        let kind = if refname.starts_with("refs/remotes/") {
            BranchKind::Remote
        } else {
            BranchKind::Local
        };
        // `/^[^/]+\/HEAD$/`
        let remote_head = name
            .strip_suffix("/HEAD")
            .is_some_and(|r| !r.is_empty() && !r.contains('/'));
        if kind == BranchKind::Remote && remote_head {
            continue;
        }
        out.push(GitBranch {
            name: name.to_owned(),
            kind,
            sha: sha.to_owned(),
            upstream: (!upstream.is_empty()).then(|| upstream.to_owned()),
            committer_date: date.to_owned(),
            current: head == "*",
        });
    }
    out
}

/// `listBranches`: local and remote-tracking branches, newest commit first,
/// in one `for-each-ref`. A failing run is its `git for-each-ref …` message.
pub async fn list_branches(cwd: &str) -> Result<Vec<GitBranch>, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let args = [
        "for-each-ref",
        BRANCH_FORMAT,
        "--sort=-committerdate",
        "refs/heads",
        "refs/remotes",
    ];
    match git(&args, Path::new(&root), GitOpts::default()).await {
        Ok(out) => Ok(parse_branch_list(&out.stdout)),
        Err(e) => Err(GitError::failed(e.message())),
    }
}

/// `refExists`: `git show-ref --verify --quiet <ref>` exits 0 (an
/// `execFileP` probe: any failure, a NUL included, is `false`).
async fn ref_exists(root: &str, r: &str) -> bool {
    exec_file_ok(
        &["show-ref", "--verify", "--quiet", r],
        Some(Path::new(root)),
        TIMEOUT_MS,
    )
    .await
    .is_some()
}

/// `checkoutBranch(cwd, { name, create, startPoint })`: the combined output.
///   * `create`: `git switch -c <name> [<startPoint>]`;
///   * a local branch: `git switch <name>`;
///   * a remote-tracking `<remote>/<rest>`: `git switch <rest>` when that
///     local exists, else `git switch --track <name>` (git picks the local
///     name);
///   * otherwise `unknown branch: <name>`.
///
/// The name is trimmed, the start point isn't; both must pass
/// [`is_valid_ref_name`] (the start point even without `create`). Git's
/// dirty-tree refusal comes back as is.
///
/// Not TS (GF731): leaving a detached HEAD whose commits are on no branch is
/// refused ([`commits_left_behind`]). Git only warns, in an output the page
/// doesn't show.
pub async fn checkout_branch(
    cwd: &str,
    name: &str,
    create: bool,
    start_point: Option<&str>,
) -> Result<String, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let name = js::trim(name);
    if !is_valid_ref_name(name) {
        return Err(GitError::failed("invalid branch name"));
    }
    if start_point.is_some_and(|s| !is_valid_ref_name(s)) {
        return Err(GitError::failed("invalid start point"));
    }
    let local_name;
    let args: Vec<&str> = if create {
        let mut args = vec!["switch", "-c", name];
        args.extend(start_point.filter(|s| !s.is_empty()));
        args
    } else if ref_exists(&root, &format!("refs/heads/{name}")).await {
        vec!["switch", name]
    } else if ref_exists(&root, &format!("refs/remotes/{name}")).await {
        // "origin/foo" → "foo": everything after the first slash.
        local_name = name.split_once('/').map_or("", |(_, rest)| rest);
        if local_name.is_empty() || !is_valid_ref_name(local_name) {
            return Err(GitError::failed("could not derive local branch name"));
        }
        if ref_exists(&root, &format!("refs/heads/{local_name}")).await {
            refuse_another_branch(&root, local_name, name, true).await?;
            vec!["switch", local_name]
        } else {
            vec!["switch", "--track", name]
        }
    } else {
        return Err(GitError::failed(format!("unknown branch: {name}")));
    };
    // `switch -c <name>` alone keeps them: the new branch starts at HEAD.
    let start = start_point.filter(|s| create && !s.is_empty());
    if (!create || start.is_some())
        && let Some((count, newest)) = commits_left_behind(&root, start).await
    {
        let short = newest.get(..10).unwrap_or(&newest);
        return Err(GitError::failed(format!(
            "{count} commit(s) here are on no branch (newest: {short}), and switching would leave them behind. Make a new branch here first to keep them, or run `git switch` in the console to leave them."
        )));
    }
    let before = submodule_commits(&root).await;
    let out = git_to_the_end(&args, Path::new(&root), GitOpts::default())
        .await
        .map_err(|e| GitError::failed(failure_text(e)))?;
    Ok(with_note(
        combined(&out),
        update_submodules(&root, before).await,
    ))
}

/// The commit recorded for each submodule in the index; empty (and no git
/// run) in a repository without `.gitmodules`.
async fn submodule_commits(root: &str) -> Vec<(String, String)> {
    if !Path::new(root).join(".gitmodules").exists() {
        return vec![];
    }
    let out = stdout_of(&["ls-files", "--stage", "-z"], root)
        .await
        .unwrap_or_default();
    out.split('\0')
        .filter_map(|e| {
            let (meta, path) = e.split_once('\t')?;
            let rest = meta.strip_prefix("160000 ")?;
            let (sha, stage) = rest.split_once(' ')?;
            (stage == "0").then(|| (path.to_owned(), sha.to_owned()))
        })
        .collect()
}

/// Not TS (GF732): git moves only the recorded commit of a submodule on a
/// pull, merge, rebase or switch. Its folder stays behind, shows up as your
/// change, and a commit of that undoes the update. So the folder of each one
/// that moved follows, when nothing in it can get lost: it was at the old
/// commit, on no branch, without changes. For the others, what to do.
async fn update_submodules(root: &str, before: Vec<(String, String)>) -> Vec<String> {
    let mut notes = vec![];
    if before.is_empty() {
        return notes;
    }
    let now = submodule_commits(root).await;
    for (path, new) in now {
        let Some((_, old)) = before.iter().find(|(p, _)| *p == path) else {
            continue;
        };
        let dir = Path::new(root).join(&path);
        // Without its own `.git` it was never set up here.
        if *old == new || !dir.join(".git").exists() {
            continue;
        }
        let sub = dir.to_string_lossy().into_owned();
        let head = head_commit(&sub).await;
        let head = head.as_deref().map(js::trim);
        if head == Some(new.as_str()) {
            continue;
        }
        let on_branch = git(
            &["symbolic-ref", "--quiet", "HEAD"],
            &dir,
            GitOpts::default(),
        )
        .await
        .is_ok();
        let clean = stdout_of(&["status", "--porcelain", "-uall"], &sub)
            .await
            .is_ok_and(|s| s.is_empty());
        let why = if head != Some(old.as_str()) || on_branch || !clean {
            "it has a branch, commits or changes of its own".to_owned()
        } else {
            let target = literal_pathspec(&path);
            let args = ["submodule", "update", "--checkout", "--", &target];
            let moved = git_to_the_end(&args, Path::new(root), HOOK_OPTS).await;
            match moved {
                Ok(_) => {
                    let short = new.get(..10).unwrap_or(&new);
                    notes.push(format!("Submodule '{path}' was updated to {short}."));
                    continue;
                }
                Err(e) => failure_text(e),
            }
        };
        notes.push(format!(
            "Submodule '{path}' is still at its old commit ({why}). Don't commit it as it is: that would undo the update. `git submodule update` in the console brings it to the new commit."
        ));
    }
    notes
}

/// `output`, then the notes, a line each.
fn with_note(mut output: String, notes: Vec<String>) -> String {
    for n in notes {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&n);
    }
    output
}

/// Refuse to use the local branch `local` in the place of the remote branch
/// `remote` that was asked for (GF697), unless both are at the same commit
/// or, with `tracking`, `local` tracks `remote`.
async fn refuse_another_branch(
    root: &str,
    local: &str,
    remote: &str,
    tracking: bool,
) -> Result<(), GitError> {
    let (here, there) = (
        format!("refs/heads/{local}"),
        format!("refs/remotes/{remote}"),
    );
    let args = [
        "for-each-ref",
        "--format=%(refname)%00%(objectname)%00%(upstream)",
        &here,
        &there,
    ];
    let out = stdout_of(&args, root).await?;
    // A pattern also lists what is under it (`refs/heads/a/b` for `a`).
    let find = |name: &str| {
        out.lines().find_map(|l| {
            let mut f = l.split('\0');
            (f.next() == Some(name)).then(|| (f.next().unwrap_or(""), f.next().unwrap_or("")))
        })
    };
    let (Some((mine, upstream)), Some((theirs, _))) = (find(&here), find(&there)) else {
        return Ok(());
    };
    if mine == theirs || (tracking && upstream == there) {
        return Ok(());
    }
    Err(GitError::failed(format!(
        "Your local branch '{local}' has other commits than '{remote}'. Nothing was changed. Check out '{local}' itself to work on yours, or make a new branch from '{remote}'."
    )))
}

/// The commits of a detached HEAD that no branch, tag, remote branch or
/// `start` holds: how many, and the newest. `None` without any (or on a
/// branch, read from the HEAD file so that this costs no git call).
async fn commits_left_behind(root: &str, start: Option<&str>) -> Option<(usize, String)> {
    let head = std::fs::read_to_string(git_dir(root)?.join("HEAD")).ok()?;
    if head.starts_with("ref: refs/heads/") && !head.contains(".invalid") {
        return None;
    }
    let mut args = vec![
        "rev-list",
        "HEAD",
        "--not",
        "--branches",
        "--tags",
        "--remotes",
    ];
    args.extend(start);
    args.push("--");
    let out = git(&args, Path::new(root), GitOpts::default()).await.ok()?;
    let mut lines = out.stdout.lines();
    let newest = lines.next()?.to_owned();
    Some((lines.count() + 1, newest))
}

/// `renameBranch`: `git branch -m <old> <new>` on the trimmed names (no
/// `-M`); git prints nothing on success, which reads `Renamed 'o' → 'n'`.
pub async fn rename_branch(cwd: &str, old_name: &str, new_name: &str) -> Result<String, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let (o, n) = (js::trim(old_name), js::trim(new_name));
    if !is_valid_ref_name(o) || !is_valid_ref_name(n) {
        return Err(GitError::failed("invalid branch name"));
    }
    let out = run_branch_command(&["branch", "-m", o, n], &root, GitOpts::default()).await?;
    Ok(if out.is_empty() {
        format!("Renamed '{o}' \u{2192} '{n}'")
    } else {
        out
    })
}

/// `deleteLocalBranch`: `git branch -d <name>`, or `-D` with `force`.
pub async fn delete_local_branch(cwd: &str, name: &str, force: bool) -> Result<String, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let name = js::trim(name);
    if !is_valid_ref_name(name) {
        return Err(GitError::failed("invalid branch name"));
    }
    let flag = if force { "-D" } else { "-d" };
    run_branch_command(&["branch", flag, name], &root, GitOpts::default()).await
}

/// `deleteRemoteBranch`: `<remote>/<branch>`, split at the first slash, as
/// `git push <remote> --delete <branch>` under the hook timeout. The remote
/// is any name git takes: `./x` pushes to the repo itself and deletes its
/// local `x`, and a remote whose name has a slash is misparsed.
pub async fn delete_remote_branch(cwd: &str, remote_ref: &str) -> Result<String, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let trimmed = js::trim(remote_ref);
    if !is_valid_ref_name(trimmed) {
        return Err(GitError::failed("invalid branch name"));
    }
    let (remote, branch) = match trimmed.split_once('/') {
        Some((remote, branch)) if !remote.is_empty() && !branch.is_empty() => (remote, branch),
        _ => return Err(GitError::failed("expected <remote>/<branch>")),
    };
    if !is_valid_ref_name(remote) || !is_valid_ref_name(branch) {
        return Err(GitError::failed("invalid remote or branch name"));
    }
    let opts = GitOpts {
        input: None,
        timeout_ms: Some(HOOK_TIMEOUT_MS),
    };
    run_branch_command(&["push", remote, "--delete", branch], &root, opts).await
}

/// A run's stdout, or the failure's text.
async fn stdout_of(args: &[&str], root: &str) -> Result<String, GitError> {
    git(args, Path::new(root), GitOpts::default())
        .await
        .map(|o| o.stdout)
        .map_err(|e| GitError::failed(failure_text(e)))
}

/// `compareBranches`: `log --oneline base..head`, `head..base` and
/// `diff --stat base...head` (no colour, no textconv), one after the other,
/// as the console report. The names aren't trimmed.
pub async fn compare_branches(cwd: &str, base: &str, head: &str) -> Result<String, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    if !is_valid_ref_name(base) || !is_valid_ref_name(head) {
        return Err(GitError::failed("invalid branch name"));
    }
    let (ahead, behind, both) = (
        format!("{base}..{head}"),
        format!("{head}..{base}"),
        format!("{base}...{head}"),
    );
    let ahead = stdout_of(&["log", "--oneline", "--no-color", &ahead], &root).await?;
    let behind = stdout_of(&["log", "--oneline", "--no-color", &behind], &root).await?;
    let stat = stdout_of(
        &[
            "diff",
            "--stat",
            "--no-color",
            "--no-textconv",
            "--no-ext-diff",
            &both,
        ],
        &root,
    )
    .await?;
    let (ahead, behind, stat) = (js::trim(&ahead), js::trim(&behind), js::trim(&stat));
    let count = |list: &str| {
        if list.is_empty() {
            0
        } else {
            list.split('\n').count()
        }
    };
    let or_none = |list: &str| {
        if list.is_empty() {
            "(none)".to_owned()
        } else {
            list.to_owned()
        }
    };
    let mut lines = vec![
        format!("# Comparing {base} \u{2194} {head}"),
        String::new(),
        format!("## {head} has {} commit(s) not in {base}:", count(ahead)),
        or_none(ahead),
        String::new(),
        format!("## {base} has {} commit(s) not in {head}:", count(behind)),
        or_none(behind),
    ];
    if !stat.is_empty() {
        lines.push(String::new());
        lines.push(format!("## File-level diff ({base}...{head}):"));
        lines.push(stat.to_owned());
    }
    Ok(lines.join("\n"))
}

/// `diffBranchAgainstWorktree`: `git diff-index -p --no-color --no-textconv
/// <branch> --` (the branch's tip against the working tree), trimmed. The
/// plumbing `diff-index -p` is `git diff <branch>` without the index
/// refresh under `index.lock` (CC 2.1.314), so it doesn't run a repo's
/// `diff.external` either; the `--` keeps a branch named like a top-level
/// file or folder (`docs`, `HEAD`) from being "ambiguous" (CC 2.1.319). A
/// name that is only a path is a bad revision.
pub async fn diff_branch_against_worktree(cwd: &str, branch: &str) -> Result<String, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    if !is_valid_ref_name(branch) {
        return Err(GitError::failed("invalid branch name"));
    }
    let args = [
        "diff-index",
        "-p",
        "--no-color",
        "--no-textconv",
        "--no-ext-diff",
        branch,
        "--",
    ];
    let out = stdout_of(&args, &root).await?;
    let out = js::trim(&out);
    Ok(if out.is_empty() {
        format!("(no differences between {branch} and the working tree)")
    } else {
        out.to_owned()
    })
}

// ------------------------- remote, pull, merge (D09) -------------------------

/// `getOriginRemoteUrl`: `git config --get remote.origin.url` in `cwd` (an
/// `execFileP` probe after `isGitInstalled`), JS-trimmed; `None` when git
/// is missing, the probe fails, or the value is blank. The last of several
/// values wins (git's `--get`).
pub async fn get_origin_remote_url(cwd: &str) -> Option<String> {
    origin_remote_url(cwd).await.unwrap_or_default()
}

/// [`get_origin_remote_url`]; `Err` when git was stopped (its time limit)
/// before it could say.
pub(crate) async fn origin_remote_url(cwd: &str) -> Result<Option<String>, ()> {
    let ask = |args: &'static [&'static str], cwd, ms| async move {
        let limit = Duration::from_millis(ms);
        match run("git", args, cwd, None, limit, EXEC_FILE_MAX_BUFFER).await {
            Ok(run) => match run.exit {
                Exit::Code(0) if !run.overflow => Ok(Some(run.stdout)),
                Exit::Code(_) => Ok(None),
                _ => Err(()),
            },
            Err(_) => Ok(None),
        }
    };
    // `isGitInstalled`, then the value.
    if ask(&["--version"], None, INSTALLED_TIMEOUT_MS)
        .await?
        .is_none()
    {
        return Ok(None);
    }
    let args = &["config", "--get", "remote.origin.url"];
    let out = ask(args, Some(Path::new(cwd)), TIMEOUT_MS).await?;
    let url = js::trim(out.as_deref().unwrap_or_default());
    Ok((!url.is_empty()).then(|| url.to_owned()))
}

/// `RemoteOp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteOp {
    Fetch,
    Pull,
    Push,
}

impl RemoteOp {
    /// `OPS`, in the route's order.
    pub const ALL: [RemoteOp; 3] = [RemoteOp::Fetch, RemoteOp::Pull, RemoteOp::Push];

    pub fn as_str(self) -> &'static str {
        match self {
            RemoteOp::Fetch => "fetch",
            RemoteOp::Pull => "pull",
            RemoteOp::Push => "push",
        }
    }

    /// `OPS.includes(op)`: exactly one of the three words.
    pub fn parse(s: &str) -> Option<RemoteOp> {
        RemoteOp::ALL.into_iter().find(|op| op.as_str() == s)
    }
}

/// What a caught git error reads as in the remote / pull / merge / rebase
/// `catch`es: a failure's output (stdout + stderr, trimmed; possibly
/// empty), or a throw's message.
fn caught_output(e: ExecError) -> String {
    match e {
        ExecError::Failure(f) => f.output(),
        ExecError::Thrown(m) => m,
    }
}

/// `gitRemote`: `fetch --all --prune`, `pull --ff-only` or a push, each
/// under the hook timeout, as the combined output. A failed fetch or pull
/// is its `git <verb> …` message; a failed push is its output alone.
///
/// Not TS: the fetch adds `--no-prune-tags`, because with
/// `fetch.pruneTags` or `remote.<name>.pruneTags` the `--prune` would also
/// delete the tags that exist only here (GF994); and the push is
/// [`push_current_branch`]. The prune is left out when a remote's `fetch`
/// setting writes straight into the local branches or tags: git would delete
/// those the remote doesn't have (GF1119).
pub async fn git_remote(cwd: &str, op: RemoteOp) -> Result<String, GitError> {
    git_remote_for(cwd, op, None).await
}

/// [`git_remote`]; a push is refused when the current branch isn't `branch`,
/// the one its question named (GF697).
pub async fn git_remote_for(
    cwd: &str,
    op: RemoteOp,
    branch: Option<&str>,
) -> Result<String, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let failed = |e: ExecError| GitError::failed(e.message());
    match op {
        RemoteOp::Fetch => {
            let prune = if PushConfig::read(&root).await.fetches_into_local_refs() {
                "--no-prune"
            } else {
                "--prune"
            };
            git(
                &["fetch", "--all", prune, "--no-prune-tags"],
                Path::new(&root),
                HOOK_OPTS,
            )
            .await
            .map(|o| combined(&o))
            .map_err(failed)
        }
        RemoteOp::Pull => {
            let before = submodule_commits(&root).await;
            let out = git_to_the_end(&["pull", "--ff-only"], Path::new(&root), HOOK_OPTS)
                .await
                .map_err(failed)?;
            Ok(with_note(
                combined(&out),
                update_submodules(&root, before).await,
            ))
        }
        RemoteOp::Push => push_current_branch(&root, branch).await,
    }
}

/// The options of a run that uses the network or runs hooks.
const HOOK_OPTS: GitOpts<'static> = GitOpts {
    input: None,
    timeout_ms: Some(HOOK_TIMEOUT_MS),
};

/// The `push.*`, `remote.*`, `branch.*` and `submodule.*` settings, in git's
/// order (a later value wins).
pub(crate) struct PushConfig(Vec<(String, Option<String>)>);

impl PushConfig {
    pub(crate) async fn read(root: &str) -> PushConfig {
        let args = [
            "config",
            "-z",
            "--get-regexp",
            r"^(push|remote|branch|submodule)\.",
        ];
        // Exit 1: nothing is set.
        let out = git(&args, Path::new(root), GitOpts::default())
            .await
            .map(|o| o.stdout)
            .unwrap_or_default();
        PushConfig(
            out.split('\0')
                .filter(|e| !e.is_empty())
                .map(|e| match e.split_once('\n') {
                    Some((k, v)) => (k.to_owned(), Some(v.to_owned())),
                    None => (e.to_owned(), None),
                })
                .collect(),
        )
    }
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        let (_, v) = self.0.iter().rev().find(|(k, _)| k == key)?;
        v.as_deref()
    }
    /// git's booleans; a key without a value is true.
    fn is_true(&self, key: &str) -> bool {
        match self.0.iter().rev().find(|(k, _)| k == key) {
            None => false,
            Some((_, None)) => true,
            Some((_, Some(v))) => !matches!(
                v.to_ascii_lowercase().as_str(),
                "" | "false" | "no" | "off" | "0"
            ),
        }
    }
    /// A remote's name under `key`; `.` is this repository, so not one.
    fn remote(&self, key: &str) -> Option<&str> {
        self.get(key).filter(|r| !r.is_empty() && *r != ".")
    }
    /// The remotes with a URL.
    pub(crate) fn remotes(&self) -> Vec<&str> {
        let mut out: Vec<&str> = vec![];
        for (k, _) in &self.0 {
            if let Some((name, "url" | "pushurl")) =
                k.strip_prefix("remote.").and_then(|r| r.rsplit_once('.'))
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
        out
    }
    /// The remote a push of `branch` goes to: its `pushRemote`,
    /// `remote.pushDefault`, its `remote`, `origin`, or the only one.
    pub(crate) fn push_remote(&self, branch: &str) -> Result<&str, String> {
        let remotes = self.remotes();
        match self
            .remote(&format!("branch.{branch}.pushremote"))
            .or_else(|| self.remote("remote.pushdefault"))
            .or_else(|| self.remote(&format!("branch.{branch}.remote")))
        {
            Some(r) => Ok(r),
            None if remotes.is_empty() => Err("no remotes configured".into()),
            None if remotes.contains(&"origin") => Ok("origin"),
            None if remotes.len() == 1 => Ok(remotes[0]),
            None => Err(format!(
                "'{branch}' has no upstream, and none of the remotes ({}) is named origin. Run `git push -u <remote> {branch}` in the console once to choose one.",
                remotes.join(", ")
            )),
        }
    }
    /// Whether a remote's `fetch` setting can write into `refs/heads/` or
    /// `refs/tags/`: `main:main`, `refs/heads/*:refs/heads/*`, `refs/*:refs/*`.
    fn fetches_into_local_refs(&self) -> bool {
        self.0
            .iter()
            .filter(|(k, _)| k.starts_with("remote.") && k.ends_with(".fetch"))
            .filter_map(|(_, v)| v.as_deref()?.split_once(':'))
            .any(|(_, dst)| {
                let fixed = dst.split('*').next().unwrap_or_default();
                let into = |refs: &str| fixed.starts_with(refs) || refs.starts_with(fixed);
                !dst.is_empty()
                    && (!dst.starts_with("refs/") || into("refs/heads/") || into("refs/tags/"))
            })
    }
    /// Where `remote.<remote>.push` sends `branch`, when that is not the
    /// branch of the same name.
    fn mapped_elsewhere(&self, remote: &str, branch: &str) -> Option<String> {
        let key = format!("remote.{remote}.push");
        let full = format!("refs/heads/{branch}");
        self.0
            .iter()
            .filter(|(k, _)| *k == key)
            .filter_map(|(_, v)| v.as_deref())
            .find_map(|spec| {
                let (src, dst) = spec.trim_start_matches('+').split_once(':')?;
                let dst = if [branch, full.as_str(), "HEAD", "@"].contains(&src) {
                    dst.to_owned()
                } else {
                    let (before, after) = src.split_once('*')?;
                    let star = full.strip_prefix(before)?.strip_suffix(after)?;
                    dst.replacen('*', star, 1)
                };
                (dst != full && dst != branch).then_some(dst)
            })
    }
}

/// Push the current branch, and nothing else, to the branch of the same name
/// (`push --no-follow-tags <remote> refs/heads/<b>:refs/heads/<b>`).
///
/// Not TS, whose plain `git push` sends (or deletes) whatever `push.default`,
/// `remote.<name>.push`, `mirror`, `push.followTags` and the submodule
/// settings say, while the question names one branch (GF993):
/// * the remote is the branch's `pushRemote`, `remote.pushDefault`, the
///   branch's `remote`, `origin`, or the only one;
/// * settings that send this branch under another name, and a mirror, are
///   refused with what to run instead: the question named neither;
/// * submodules are checked, never pushed;
/// * `-u` makes the pushed branch the upstream when there is none, as TS
///   does, or when it has another name (a new branch made from
///   `origin/main`, which a plain push always refuses, GF997). Not when the
///   branch is pushed and pulled in different places on purpose (a push
///   remote of its own, `push.default` `current`, `matching` or `nothing`).
///
/// `named` is the branch the question named: another one now is refused.
async fn push_current_branch(root: &str, named: Option<&str>) -> Result<String, GitError> {
    let refuse = |m: String| Err(GitError::failed(m));
    let head = git(
        &["symbolic-ref", "--quiet", "HEAD"],
        Path::new(root),
        GitOpts::default(),
    )
    .await
    .map(|o| js::trim(&o.stdout).to_owned())
    .unwrap_or_default();
    let Some(branch) = head.strip_prefix("refs/heads/") else {
        return refuse("no current branch (detached HEAD)".into());
    };
    if let Some(named) = named.filter(|n| *n != branch) {
        return refuse(format!(
            "The current branch is now '{branch}', not '{named}'. Nothing was pushed."
        ));
    }
    let config = PushConfig::read(root).await;
    let tracked = config.remote(&format!("branch.{branch}.remote"));
    let remote = match config.push_remote(branch) {
        Ok(r) => r,
        Err(m) => return refuse(m),
    };
    // Neither may read as an option.
    if remote.starts_with('-') || branch.starts_with('-') {
        return refuse("invalid remote or branch name".into());
    }
    if config.is_true(&format!("remote.{remote}.mirror")) {
        return refuse(format!(
            "'{remote}' is set up as a mirror: a push there replaces every branch and tag, not only '{branch}'. Nothing was pushed. Run `git push {remote}` in the console if you want that."
        ));
    }
    let default = config
        .get("push.default")
        .unwrap_or("simple")
        .to_ascii_lowercase();
    let full = format!("refs/heads/{branch}");
    let upstream = tracked.and_then(|_| config.get(&format!("branch.{branch}.merge")));
    let other_upstream = upstream.filter(|u| *u != full && tracked == Some(remote));
    let elsewhere = config.mapped_elsewhere(remote, branch).or_else(|| {
        other_upstream
            .filter(|_| matches!(default.as_str(), "upstream" | "tracking"))
            .map(str::to_owned)
    });
    if let Some(target) = elsewhere {
        let target = target.strip_prefix("refs/heads/").unwrap_or(&target);
        return refuse(format!(
            "Your git settings push '{branch}' to '{target}' on '{remote}', a different name. Nothing was pushed. Run `git push {remote} {branch}:{target}` in the console if you want that."
        ));
    }
    let same_place = tracked.is_none() || tracked == Some(remote);
    let set_upstream = same_place
        && upstream != Some(full.as_str())
        && !matches!(default.as_str(), "current" | "matching" | "nothing");
    let submodules = match config.get("push.recursesubmodules") {
        Some(v) => !matches!(
            v.to_ascii_lowercase().as_str(),
            "no" | "false" | "off" | "0"
        ),
        None => config.is_true("submodule.recurse"),
    };
    let spec = format!("{full}:{full}");
    let mut args = vec!["push", "--no-follow-tags"];
    if submodules {
        args.push("--recurse-submodules=check");
    }
    if set_upstream {
        args.push("-u");
    }
    args.extend([remote, &spec]);
    git(&args, Path::new(root), HOOK_OPTS)
        .await
        .map(|o| combined(&o))
        .map_err(|e| GitError::failed(caught_output(e)))
}

/// `PullMergeResult` / `RebaseResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    /// `{ ok: true, output }`.
    Ok(String),
    /// `{ ok: false, kind: "conflicts", conflicts, output }`: git failed and
    /// the tree has unmerged paths (it is left mid-merge or mid-rebase).
    Conflicts {
        conflicts: Vec<String>,
        output: String,
    },
    /// `{ ok: false, kind: "error", message }`.
    Error(String),
}

impl MergeOutcome {
    /// In TS key order.
    pub fn to_json(&self) -> Value {
        match self {
            MergeOutcome::Ok(output) => json!({"ok": true, "output": output}),
            MergeOutcome::Conflicts { conflicts, output } => json!({
                "ok": false,
                "kind": "conflicts",
                "conflicts": conflicts,
                "output": output,
            }),
            MergeOutcome::Error(message) => {
                json!({"ok": false, "kind": "error", "message": message})
            }
        }
    }
}

/// `listConflicts`: `git diff --name-only --diff-filter=U -z`, each path
/// JS-trimmed and blank ones dropped; `[]` when that fails.
pub async fn list_conflicts(root: &str) -> Vec<String> {
    match git(
        &[
            "diff",
            "--name-only",
            "--no-ext-diff",
            "--diff-filter=U",
            "-z",
        ],
        Path::new(root),
        GitOpts::default(),
    )
    .await
    {
        Ok(o) => o
            .stdout
            .split('\0')
            .map(js::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        Err(_) => vec![],
    }
}

/// The shared run of `pullWithMerge`, `mergeBranchIntoCurrent` and
/// `rebaseCurrentOnto` in `root`, under the hook timeout: the combined
/// output, or on any failure the unmerged paths it left with the output, or
/// the output (`fallback` when blank) as the error.
///
/// Not TS:
/// * the error says so when git stopped without conflicts but left the merge
///   or rebase open (GF729, GF996: a hook, a signing program, `rerere`);
/// * conflicts that were there before are an error that says so (GF735):
///   nothing was merged, so they aren't this command's to resolve;
/// * submodules follow ([`update_submodules`]).
async fn merge_like(args: &[&str], root: &str, fallback: &str) -> MergeOutcome {
    let open_before = operation_in_progress(root);
    let before = submodule_commits(root).await;
    let output = match git_to_the_end(args, Path::new(root), HOOK_OPTS).await {
        Ok(o) => {
            let notes = update_submodules(root, before).await;
            return MergeOutcome::Ok(with_note(combined(&o), notes));
        }
        Err(e) => caught_output(e),
    };
    let conflicts = list_conflicts(root).await;
    let open = operation_in_progress(root);
    // A squash merge has no `MERGE_HEAD`, but this.
    let squash = || git_dir(root).is_some_and(|d| d.join("SQUASH_MSG").exists());
    if !conflicts.is_empty() {
        if let Some(op) = open_before {
            let op = op.as_str();
            return MergeOutcome::Error(format!(
                "A {op} is already open, with conflicts in: {}. Nothing new was started. Finish it, or undo it with `git {op} --abort`.",
                conflicts.join(", ")
            ));
        }
        if open.is_none() && !squash() {
            return MergeOutcome::Error(format!(
                "There are unresolved conflicts from before in: {}. Nothing new was started. Resolve them first.",
                conflicts.join(", ")
            ));
        }
        return MergeOutcome::Conflicts { conflicts, output };
    }
    let message = js::trim(&output);
    let mut message = if message.is_empty() {
        fallback.to_owned()
    } else {
        message.to_owned()
    };
    if open_before.is_none()
        && let Some(op) = open
    {
        let op = op.as_str();
        message.push_str(&format!(
            "\nThe {op} stopped without conflicts and is still open. Finish it with `git {op} --continue`, or undo it with `git {op} --abort`."
        ));
    }
    MergeOutcome::Error(message)
}

fn not_a_repo_outcome() -> MergeOutcome {
    MergeOutcome::Error("not a git repository".into())
}

/// `pullWithMerge`: `git pull --no-rebase --no-edit` (never an editor, never
/// a rebase).
pub async fn pull_with_merge(cwd: &str) -> MergeOutcome {
    let Some(root) = get_repo_root(cwd).await else {
        return not_a_repo_outcome();
    };
    merge_like(
        &["pull", "--no-rebase", "--no-edit"],
        &root,
        "git pull failed",
    )
    .await
}

/// `mergeBranchIntoCurrent`: `git merge --no-edit <name>` on the JS-trimmed
/// name. Not TS: it passes `--no-rebase` too, which `git merge` doesn't
/// have, so every merge there ends in git's usage (GF730).
pub async fn merge_branch_into_current(cwd: &str, name: &str) -> MergeOutcome {
    let Some(root) = get_repo_root(cwd).await else {
        return not_a_repo_outcome();
    };
    let trimmed = js::trim(name);
    if !is_valid_ref_name(trimmed) {
        return MergeOutcome::Error("invalid branch name".into());
    }
    merge_like(&["merge", "--no-edit", trimmed], &root, "git merge failed").await
}

/// `rebaseCurrentOnto`: `git rebase <onto>` on the JS-trimmed name.
pub async fn rebase_current_onto(cwd: &str, onto: &str) -> MergeOutcome {
    let Some(root) = get_repo_root(cwd).await else {
        return not_a_repo_outcome();
    };
    let trimmed = js::trim(onto);
    if !is_valid_ref_name(trimmed) {
        return MergeOutcome::Error("invalid branch name".into());
    }
    merge_like(&["rebase", trimmed], &root, "git rebase failed").await
}

/// `checkoutAndRebaseOnto`: [`checkout_branch`] to `branch` (its error's
/// message is the error), then [`rebase_current_onto`]. Not TS (GF731):
/// `onto` is checked before the switch, so a bad one changes nothing.
pub async fn checkout_and_rebase_onto(cwd: &str, branch: &str, onto: &str) -> MergeOutcome {
    let Some(root) = get_repo_root(cwd).await else {
        return not_a_repo_outcome();
    };
    let onto = js::trim(onto);
    if !is_valid_ref_name(onto) {
        return MergeOutcome::Error("invalid branch name".into());
    }
    let commit = format!("{onto}^{{commit}}");
    let sha = match git(
        &["rev-parse", "--verify", "--quiet", &commit],
        Path::new(&root),
        GitOpts::default(),
    )
    .await
    {
        Ok(o) => js::trim(&o.stdout).to_owned(),
        Err(ExecError::Thrown(m)) => return MergeOutcome::Error(m),
        Err(_) => return MergeOutcome::Error(format!("nothing to rebase onto: '{onto}'")),
    };
    // A remote branch's local twin would be rewritten in its place (GF697).
    let name = js::trim(branch);
    if let Some((_, local)) = name.split_once('/')
        && is_valid_ref_name(name)
        && !ref_exists(&root, &format!("refs/heads/{name}")).await
        && let Err(e) = refuse_another_branch(&root, local, name, false).await
    {
        return MergeOutcome::Error(e.message);
    }
    if let Err(e) = checkout_branch(cwd, branch, false, None).await {
        return MergeOutcome::Error(e.message);
    }
    // `HEAD` is another commit after the switch.
    let onto = if onto == "HEAD" { &sha } else { onto };
    rebase_current_onto(cwd, onto).await
}

// ----------------------------- stage, commit (D08) -----------------------------

/// `StageOp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageOp {
    Stage,
    Unstage,
    Discard,
    Remove,
}

impl StageOp {
    /// The route's `OPS`, in its order.
    pub const ALL: [StageOp; 4] = [
        StageOp::Stage,
        StageOp::Unstage,
        StageOp::Discard,
        StageOp::Remove,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            StageOp::Stage => "stage",
            StageOp::Unstage => "unstage",
            StageOp::Discard => "discard",
            StageOp::Remove => "remove",
        }
    }
    pub fn parse(s: &str) -> Option<StageOp> {
        StageOp::ALL.into_iter().find(|op| op.as_str() == s)
    }
}

/// `new Map(status.files.map((f) => [f.path, f]))`: a later entry for the
/// same path wins.
fn files_by_path(files: &[GitFileChange]) -> std::collections::HashMap<&str, &GitFileChange> {
    files.iter().map(|f| (f.path.as_str(), f)).collect()
}

/// `git(args, root)` where a failure is only collected (`errors.push(err
/// .message)`).
async fn collect_failure(args: &[&str], root: &str, errors: &mut Vec<String>) {
    if let Err(e) = git(args, Path::new(root), GitOpts::default()).await {
        errors.push(e.message().to_owned());
    }
}

/// `["<verb>", ..., "--", ...paths.map(literalPathspec)]`.
fn with_paths(head: &[&str], paths: &[&str]) -> Vec<String> {
    let head = head.iter().chain(&["--"]).map(|s| s.to_string());
    head.chain(paths.iter().map(|p| literal_pathspec(p)))
        .collect()
}

/// `args` as the `&[&str]` [`git`] takes.
fn strs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

/// One of git's seven unmerged pairs.
fn is_unmerged(f: &GitFileChange) -> bool {
    f.index == "U"
        || f.worktree == "U"
        || matches!(
            (f.index.as_str(), f.worktree.as_str()),
            ("A", "A") | ("D", "D")
        )
}

/// Refuse `paths` while one still has a conflict's markers (GF729): `add`
/// marks it as resolved, and the markers get committed.
fn refuse_conflict_markers<'a>(
    root: &str,
    paths: impl Iterator<Item = &'a str>,
) -> Result<(), GitError> {
    let mut marked = vec![];
    for p in paths {
        let target = crate::node_path::resolve(&[root, p]);
        if !target.starts_with(&format!("{root}/")) {
            continue;
        }
        let Ok(text) = std::fs::read(&target) else {
            continue;
        };
        let has = |marker: &[u8]| text.split(|b| *b == b'\n').any(|l| l.starts_with(marker));
        if has(b"<<<<<<< ") && has(b">>>>>>> ") {
            marked.push(p);
        }
    }
    if marked.is_empty() {
        return Ok(());
    }
    Err(GitError::failed(format!(
        "Conflict markers are still in: {}. Nothing was staged or committed. Resolve them first; if the lines belong there, use `git add` and `git commit` in the console.",
        marked.join(", ")
    )))
}

/// What stands where git would write `path`: a file or a link in the place
/// of one of its folders, or something at the path itself. An empty folder is
/// not in the way (git removes it).
fn in_the_way(root: &str, path: &str) -> Option<String> {
    let mut at = String::new();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        if !at.is_empty() {
            at.push('/');
        }
        at.push_str(part);
        let full = Path::new(root).join(&at);
        let meta = std::fs::symlink_metadata(&full).ok()?;
        let taken = if parts.peek().is_some() {
            !meta.is_dir()
        } else {
            !meta.is_dir() || holds_a_file(&full)
        };
        if taken {
            return Some(at);
        }
    }
    None
}

/// Whether anything but folders is under `dir` (or it can't be read).
fn holds_a_file(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    entries.into_iter().any(|e| match e {
        Ok(e) => match e.file_type() {
            Ok(t) if t.is_dir() => holds_a_file(&e.path()),
            _ => true,
        },
        Err(_) => true,
    })
}

/// Refuse the listed `paths` that are repositories of their own (GF712):
/// `rm -f` of a submodule deletes its folder with everything in it that was
/// never committed, a rollback does nothing or (`submodule.recurse`) drops
/// its edits, and a nested repository's files aren't this one's.
fn refuse_repositories(status: &GitStatus, paths: &[&str], what: &str) -> Result<(), GitError> {
    let own: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|p| {
            status.submodules.iter().any(|s| s == p)
                || (p.ends_with('/') && status.files.iter().any(|f| f.untracked && f.path == **p))
        })
        .collect();
    if own.is_empty() {
        return Ok(());
    }
    Err(GitError::failed(format!(
        "A repository of its own (a submodule or a nested one): {}. {what} here could lose changes in it that are saved nowhere else, so nothing was changed. Use git in that folder, or the console.",
        own.join(", ")
    )))
}

/// Refuse to stage a nested repository: git would record only a pointer to
/// its commit, and none of its files (GF712).
fn refuse_nested(status: &GitStatus, paths: &[&str]) -> Result<(), GitError> {
    let nested: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|p| p.ends_with('/') && status.files.iter().any(|f| f.untracked && f.path == **p))
        .collect();
    if nested.is_empty() {
        return Ok(());
    }
    Err(GitError::failed(format!(
        "A git repository of its own: {}. Adding it would record only a pointer to its commit, not its files, so nothing was staged. Use `git submodule add`, or `git add` in the console if you want that.",
        nested.join(", ")
    )))
}

/// A name as the disk may compare it: composed, in lower case.
fn folded(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    name.nfc().collect::<String>().to_lowercase()
}

/// Refuse to roll back or delete a file that git also has under another name
/// (GF807): `A.txt` and `a.txt`, or two spellings of one accent, are one file
/// on most Mac and Windows disks, so the other name's edit would go too.
async fn refuse_shared_files(root: &str, paths: &[&str]) -> Result<(), GitError> {
    if !cfg!(target_os = "macos") && !Path::new(root).join(".GIT").exists() {
        return Ok(());
    }
    // The whole index, however large.
    let run = spawn_run_with(
        "git",
        &["ls-files", "-z"],
        Some(Path::new(root)),
        None,
        Duration::from_millis(TIMEOUT_MS),
        16 * MAX_BUFFER,
        GIT_ENV,
        GIT_ENV_REMOVED,
    )
    .await
    .map_err(|e| ExecError::Thrown(e.message))
    .and_then(|run| failure_of(&["ls-files"], run))
    .map_err(|e| GitError::failed(e.message()))?;
    let asked: std::collections::HashMap<String, &str> =
        paths.iter().map(|p| (folded(p), *p)).collect();
    let id = |p: &str| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let m = std::fs::symlink_metadata(Path::new(root).join(p)).ok()?;
            Some((m.dev(), m.ino()))
        }
        #[cfg(not(unix))]
        std::fs::canonicalize(Path::new(root).join(p)).ok()
    };
    for other in run.stdout.split('\0').filter(|o| !o.is_empty()) {
        if let Some(p) = asked.get(&folded(other))
            && *p != other
            && let Some(file) = id(p)
            && id(other) == Some(file)
        {
            return Err(GitError::failed(format!(
                "On this disk '{p}' is the same file as '{other}', which git keeps separately (the names differ only in upper and lower case, or in how an accent is written). Nothing was changed, because that would change both."
            )));
        }
    }
    Ok(())
}

/// Refuse to commit a submodule whose folder is at an older commit than the
/// recorded one (GF732): that is what a pull or switch leaves, and the commit
/// would undo the update.
async fn refuse_submodules_going_back(root: &str, paths: &[&str]) -> Result<(), GitError> {
    for path in paths {
        let sub = Path::new(root).join(path).to_string_lossy().into_owned();
        let Some(here) = head_commit(&sub).await else {
            continue;
        };
        let here = js::trim(&here);
        for recorded in [format!(":0:{path}"), format!("HEAD:{path}")] {
            let args = ["rev-parse", "--verify", "--quiet", &recorded];
            let Ok(recorded) = stdout_of(&args, root).await else {
                continue;
            };
            let recorded = js::trim(&recorded);
            if recorded == here {
                continue;
            }
            let args = ["merge-base", "--is-ancestor", here, recorded];
            let newer = match git(&args, Path::new(&sub), GitOpts::default()).await {
                Ok(_) => true,
                // 1: it isn't. Anything else: its commit isn't there yet.
                Err(ExecError::Failure(f)) => f.exit_code != 1,
                Err(_) => false,
            };
            if newer {
                return Err(GitError::failed(format!(
                    "Submodule '{path}' is at an older commit than this branch records, as after a pull or a switch. Committing it would undo its update, so nothing was committed. Run `git submodule update` in the console first, or commit it there if you want the old one."
                )));
            }
        }
    }
    Ok(())
}

/// "Rollback" of the listed paths. Not TS, whose `reset` + `checkout` +
/// `clean -fd` of every path deletes files no commit has (GF252, GF729,
/// GF959, GF960):
/// * while a merge or rebase is open it is refused: it would drop the other
///   side's changes from the result;
/// * a changed or deleted tracked file gets HEAD's version back; a new one
///   (`A`, also `add -N`; a copy) is only unstaged, and stays on disk;
/// * a rename gets its old file back; the new one goes only when it still
///   has the old text;
/// * a file that is unstaged but still there (`rm --cached`) stays as it is;
/// * nothing is done when something else is in the place of a file to bring
///   back;
/// * an untracked file is deleted, as the question says; nothing else is.
async fn discard(root: &str, paths: &[&str]) -> Result<(), GitError> {
    let status = get_status(root).await?;
    if let Some(op) = status.operation {
        let op = op.as_str();
        return Err(GitError::failed(format!(
            "A {op} is open, so nothing was rolled back: that would drop changes the {op} brings in. Finish it, or undo all of it with `git {op} --abort` in the console."
        )));
    }
    refuse_repositories(&status, paths, "A rollback")?;
    refuse_shared_files(root, paths).await?;
    // `status` can list one path twice: `D  f` and `?? f`.
    let (mut unstage, mut restore, mut rebuild, mut clean) = (vec![], vec![], vec![], vec![]);
    // (old, new) of each rename.
    let mut renames: Vec<(&str, &str)> = vec![];
    let mut blocked: Vec<(&str, String)> = vec![];
    let mut seen = std::collections::HashSet::new();
    for p in paths.iter().copied().filter(|p| seen.insert(*p)) {
        let untracked = status.files.iter().any(|f| f.path == p && f.untracked);
        let Some(f) = status.files.iter().find(|f| f.path == p && !f.untracked) else {
            if untracked {
                clean.push(p);
            }
            continue;
        };
        let (x, y) = (f.index.as_str(), f.worktree.as_str());
        unstage.push(p);
        if is_unmerged(f) {
            // Both deleted, deleted by us, added by them: HEAD has no such
            // file, so it only leaves the index.
            if matches!((x, y), ("D", "D") | ("D", "U") | ("U", "A")) {
                continue;
            }
        } else if x == "R" || y == "R" {
            let old = f.old_path.as_deref().filter(|o| !o.is_empty());
            let Some(old) = old.filter(|_| x != "C" && y != "C" && x != y) else {
                return Err(GitError::failed(format!(
                    "'{p}' was renamed more than once, so nothing was rolled back. Unstage it first."
                )));
            };
            if let Some(what) = in_the_way(root, old) {
                blocked.push((old, what));
                continue;
            }
            unstage.push(old);
            restore.push(old);
            renames.push((old, p));
            continue;
        } else if x == "A" || x == "C" || y == "A" || y == "C" {
            if y == "D" {
                // Only the index still has it: back on disk first.
                match in_the_way(root, p) {
                    Some(what) => blocked.push((p, what)),
                    None => rebuild.push(p),
                }
            }
            continue;
        }
        let on_disk = std::fs::symlink_metadata(Path::new(root).join(p));
        let replaced = matches!(&on_disk, Ok(m) if m.is_dir())
            && [x, y].iter().any(|c| matches!(*c, "D" | "T"));
        if on_disk.is_err() || replaced {
            if let Some(what) = in_the_way(root, p) {
                blocked.push((p, what));
                continue;
            }
        } else if x == "D" {
            continue;
        }
        restore.push(p);
    }
    if !blocked.is_empty() {
        let list: Vec<String> = blocked
            .iter()
            .map(|(p, what)| format!("'{p}' ('{what}' is there now)"))
            .collect();
        return Err(GitError::failed(format!(
            "Something else is in the place of: {}. Nothing was rolled back. Move it away first.",
            list.join(", ")
        )));
    }
    // The first failure ends it: what follows relies on it.
    on_paths(root, &["restore", "--worktree"], &rebuild).await?;
    on_paths(root, &["reset", "HEAD"], &unstage).await?;
    on_paths(root, &["checkout"], &restore).await?;
    for (old, new) in renames {
        if same_as_head(root, old, new).await {
            clean.push(new);
        }
    }
    on_paths(root, &["clean", "-fd"], &clean).await
}

/// `head`, with git told to take the names as they are when one has a
/// decomposed accent: on a Mac it composes its arguments, and then doesn't
/// find the name it listed itself (GF807).
fn spelled_as_given<'a>(head: &[&'a str], paths: &[&str]) -> Vec<&'a str> {
    let decomposed = |p: &&str| !p.is_ascii() && !unicode_normalization::is_nfc(p);
    let mut out = vec![];
    if cfg!(target_os = "macos") && paths.iter().any(decomposed) {
        out.extend(["-c", "core.precomposeunicode=false"]);
    }
    out.extend(head);
    out
}

/// `git <head> -- <paths>`; nothing for no paths.
async fn on_paths(root: &str, head: &[&str], paths: &[&str]) -> Result<(), GitError> {
    if paths.is_empty() {
        return Ok(());
    }
    let args = with_paths(&spelled_as_given(head, paths), paths);
    match git(&strs(&args), Path::new(root), GitOpts::default()).await {
        Ok(_) => Ok(()),
        Err(e) => Err(GitError::failed(e.message())),
    }
}

/// Whether the file `new` holds just what HEAD has at `old`.
async fn same_as_head(root: &str, old: &str, new: &str) -> bool {
    let full = Path::new(root).join(new);
    if !std::fs::symlink_metadata(full).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let old = format!("HEAD:{old}");
    let head = stdout_of(&["rev-parse", "--verify", "--quiet", &old], root).await;
    let now = stdout_of(&["hash-object", "--", new], root).await;
    head.is_ok() && head == now
}

/// `stagePaths(cwd, paths, op)`: no paths is done before anything runs.
/// * `stage`: `add -A --` of the paths status lists with a worktree change
///   (an unknown or fully staged path is dropped; none left is done);
/// * `unstage`: `restore --staged --` of every path;
/// * `discard`: [`discard`];
/// * `remove`: `rm -f --` of the listed tracked paths, then an `unlink` of
///   each untracked one (ENOENT is fine); failures collected.
///
/// Not TS: repositories of their own are refused (GF712), and so are a
/// rollback or delete of a file that git has under two names (GF807).
///
/// Collected failures are one `git-failed`, joined with `; `. The paths
/// always come after `--`, so none is an option.
pub async fn stage_paths(cwd: &str, paths: &[String], op: StageOp) -> Result<(), GitError> {
    if paths.is_empty() {
        return Ok(());
    }
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let all: Vec<&str> = paths.iter().map(String::as_str).collect();
    let failed = |e: ExecError| GitError::failed(e.message());
    match op {
        StageOp::Stage => {
            let status = get_status(&root).await?;
            let by_path = files_by_path(&status.files);
            let to_stage: Vec<&str> = all
                .iter()
                .copied()
                .filter(|p| by_path.get(p).is_some_and(|f| f.worktree != " "))
                .collect();
            if to_stage.is_empty() {
                return Ok(());
            }
            refuse_nested(&status, &to_stage)?;
            refuse_conflict_markers(
                &root,
                to_stage
                    .iter()
                    .copied()
                    .filter(|p| by_path.get(p).is_some_and(|f| is_unmerged(f))),
            )?;
            git(
                &strs(&with_paths(&["add", "-A"], &to_stage)),
                Path::new(&root),
                GitOpts::default(),
            )
            .await
            .map_err(failed)?;
        }
        StageOp::Unstage => {
            git(
                &strs(&with_paths(&["restore", "--staged"], &all)),
                Path::new(&root),
                GitOpts::default(),
            )
            .await
            .map_err(failed)?;
        }
        StageOp::Discard => {
            discard(&root, &all).await?;
        }
        StageOp::Remove => {
            let status = get_status(&root).await?;
            let by_path = files_by_path(&status.files);
            let (mut tracked, mut untracked) = (vec![], vec![]);
            for p in &all {
                let Some(f) = by_path.get(p) else { continue };
                if f.untracked {
                    untracked.push(*p);
                } else {
                    tracked.push(*p);
                }
            }
            // Not TS (GF712, GF807).
            refuse_repositories(&status, &all, "Deleting it")?;
            if !tracked.is_empty() || !untracked.is_empty() {
                refuse_shared_files(&root, &all).await?;
            }
            let mut errors = vec![];
            if !tracked.is_empty() {
                let args = with_paths(&spelled_as_given(&["rm", "-f"], &tracked), &tracked);
                collect_failure(&strs(&args), &root, &mut errors).await;
            }
            for p in untracked {
                // `unlink(join(root, p))`: `p` is a path git listed, relative
                // to the root. `join` keeps a trailing `/` (an untracked
                // nested repo), so Node's message names it.
                let target = crate::node_path::join(&[&root, p]);
                if !target.starts_with(&format!("{root}/")) {
                    continue;
                }
                match crate::node_fs::sys::unlink(Path::new(&target)) {
                    Ok(()) => {}
                    Err(e) if e.code == "ENOENT" => {}
                    Err(e) => errors.push(e.message),
                }
            }
            if !errors.is_empty() {
                return Err(GitError::failed(errors.join("; ")));
            }
        }
    }
    Ok(())
}

/// `getDiffForCommit(cwd, paths)`: one diff of the given paths for the
/// commit-message model. Tracked ones (anything status doesn't list as
/// untracked) are `diff-index -p --no-color --no-textconv HEAD --`, from
/// HEAD to the working tree (plumbing: `git diff HEAD` without the index
/// refresh, CC 2.1.314; with no HEAD yet it fails, `git diff-index exited
/// 128: fatal: bad revision 'HEAD'`); each untracked one is its
/// `--no-index` diff against `/dev/null`. The non-empty parts are joined
/// with a newline. Status runs on `cwd` (it finds the root again); the
/// first failure is the error.
pub async fn get_diff_for_commit(cwd: &str, paths: &[String]) -> Result<String, GitError> {
    if paths.is_empty() {
        return Ok(String::new());
    }
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let status = get_status(cwd).await?;
    let untracked: std::collections::HashSet<&str> = status
        .files
        .iter()
        .filter(|f| f.untracked)
        .map(|f| f.path.as_str())
        .collect();
    let (new_files, tracked): (Vec<&str>, Vec<&str>) = paths
        .iter()
        .map(String::as_str)
        .partition(|p| untracked.contains(p));
    let mut parts = vec![];
    if !tracked.is_empty() {
        let args = with_paths(
            &[
                "diff-index",
                "-p",
                "--no-color",
                "--no-textconv",
                "--no-ext-diff",
                "HEAD",
            ],
            &tracked,
        );
        let out = git(&strs(&args), Path::new(&root), GitOpts::default())
            .await
            .map_err(|e| GitError::failed(e.message()))?;
        if !out.stdout.is_empty() {
            parts.push(out.stdout);
        }
    }
    for p in new_files {
        let diff = diff_no_index(&root, p).await.map_err(GitError::failed)?;
        if !diff.diff.is_empty() {
            parts.push(diff.diff);
        }
    }
    Ok(parts.join("\n"))
}

/// `CommitResult`'s success: `{ ok: true, sha, subject }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
}

impl Commit {
    pub fn to_json(&self) -> Value {
        json!({"ok": true, "sha": self.sha, "subject": self.subject})
    }
}

/// `commitStaged(cwd, message)`: `commit -F - --cleanup=whitespace` (not
/// TS's `strip`, which drops every line that starts with `#`, GF995) with the
/// message on stdin, under the hook timeout (pre-commit hooks), then `log -1
/// --pretty=%H%n%s` for the new commit's sha and subject (each JS-trimmed).
/// A failure is its `git <verb> …` message.
pub async fn commit_staged(cwd: &str, message: &str) -> Result<Commit, GitError> {
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    if js::trim(message).is_empty() {
        return Err(GitError::failed("commit message required"));
    }
    let failed = |e: ExecError| GitError::failed(e.message());
    let opts = GitOpts {
        input: Some(message),
        timeout_ms: Some(HOOK_TIMEOUT_MS),
    };
    git_to_the_end(
        &["commit", "-F", "-", "--cleanup=whitespace"],
        Path::new(&root),
        opts,
    )
    .await
    .map_err(failed)?;
    let out = git(
        &["log", "-1", "--pretty=%H%n%s"],
        Path::new(&root),
        GitOpts::default(),
    )
    .await
    .map_err(failed)?;
    let mut lines = out.stdout.split('\n');
    let sha = js::trim(lines.next().unwrap_or_default()).to_owned();
    let subject = js::trim(lines.next().unwrap_or_default()).to_owned();
    Ok(Commit { sha, subject })
}

/// The commit route: stage `paths`, then [`commit_staged`]; no paths is
/// just the commit.
///
/// Not TS:
/// * files that are staged but not in `paths` would be committed too. They
///   are named and the commit refused (GF958). In an open merge or rebase
///   they belong to it;
/// * a file that still has conflict markers is refused (GF729);
/// * a submodule that would go back to an older commit is refused (GF732);
/// * when git refuses the commit (a hook), the index is put back as it was
///   (GF958).
pub async fn commit_paths(cwd: &str, message: &str, paths: &[String]) -> Result<Commit, GitError> {
    if paths.is_empty() {
        return commit_staged(cwd, message).await;
    }
    let Some(root) = get_repo_root(cwd).await else {
        return Err(not_a_repo());
    };
    let status = get_status(&root).await?;
    let ticked = |f: &&GitFileChange| paths.contains(&f.path);
    if status.operation.is_none() {
        let others: Vec<&str> = status
            .files
            .iter()
            .filter(|f| !f.untracked && f.index != " " && !is_unmerged(f) && !ticked(f))
            .map(|f| f.path.as_str())
            .collect();
        if !others.is_empty() {
            return Err(GitError::failed(format!(
                "Staged but not selected, so the commit would include: {}. Nothing was committed. Select or unstage them first.",
                others.join(", ")
            )));
        }
    }
    if status.operation.is_some() {
        refuse_conflict_markers(
            &root,
            status.files.iter().filter(ticked).map(|f| f.path.as_str()),
        )?;
    }
    let (mut submodules, mut listed) = (vec![], vec![]);
    for f in status.files.iter().filter(ticked) {
        listed.push(f.path.as_str());
        if status.submodules.contains(&f.path) {
            submodules.push(f.path.as_str());
        }
    }
    refuse_nested(&status, &listed)?;
    refuse_submodules_going_back(&root, &submodules).await?;
    let before = IndexBefore::read(&root).await;
    stage_paths(&root, paths, StageOp::Stage).await?;
    let staged = index_entries(&root).await;
    let result = commit_staged(&root, message).await;
    if result.is_err() && staged.is_some() && staged == index_entries(&root).await {
        before.put_back(&root).await;
    }
    result
}

/// What the index holds (`ls-files --stage -z`), whatever its cached stats.
async fn index_entries(root: &str) -> Option<String> {
    stdout_of(&["ls-files", "--stage", "-z"], root).await.ok()
}

/// HEAD's commit, `None` before the first one.
async fn head_commit(root: &str) -> Option<String> {
    stdout_of(&["rev-parse", "--verify", "--quiet", "HEAD"], root)
        .await
        .ok()
}

/// The index file before the commit route staged anything.
struct IndexBefore {
    /// The file, and its bytes (`None`: there was none yet).
    file: Option<(PathBuf, Option<Vec<u8>>)>,
    head: Option<String>,
}

impl IndexBefore {
    async fn read(root: &str) -> IndexBefore {
        let file = git_dir(root).and_then(|dir| {
            let index = dir.join("index");
            match std::fs::read(&index) {
                Ok(bytes) => Some((index, Some(bytes))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some((index, None)),
                Err(_) => None,
            }
        });
        IndexBefore {
            file,
            head: head_commit(root).await,
        }
    }

    /// Best effort, under git's own `index.lock`. Not once there is a new
    /// commit (only what came after it failed).
    async fn put_back(self, root: &str) {
        let Some((index, bytes)) = self.file else {
            return;
        };
        if head_commit(root).await != self.head {
            return;
        }
        let lock = index.with_file_name("index.lock");
        let Ok(mut file) = std::fs::File::create_new(&lock) else {
            return;
        };
        let done = match bytes {
            Some(bytes) => std::fs::metadata(&index)
                .and_then(|m| std::fs::set_permissions(&lock, m.permissions()))
                .and_then(|()| std::io::Write::write_all(&mut file, &bytes))
                .and_then(|()| std::fs::rename(&lock, &index)),
            None => std::fs::remove_file(&index).and_then(|()| std::fs::remove_file(&lock)),
        };
        if done.is_err() {
            let _ = std::fs::remove_file(&lock);
        }
    }
}

// ----------------------- base divergence (CC 2.1.348) -----------------------

/// `getBaseDivergence`'s `opts`: what the branch's PR / MR says, if it has
/// one. Both are JS strings from the CLI's JSON ([`crate::js_string`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct BaseDivergenceOpts<'a> {
    /// `prBase`: the branch the PR merges into (`baseRefName` /
    /// `target_branch`).
    pub pr_base: Option<&'a str>,
    /// `prHeadOid`: the open PR's head commit (`headRefOid` / `sha`).
    pub pr_head_oid: Option<&'a str>,
}

/// `getBaseDivergence`'s runs: `{ timeoutMs: 5_000 }`.
const BASE_DIVERGENCE_OPTS: GitOpts<'static> = GitOpts {
    input: None,
    timeout_ms: Some(5_000),
};

/// `getBaseDivergence`'s `quiet(args)`: the run's JS-trimmed stdout, `None`
/// when it failed.
async fn quiet_stdout(args: &[&str], root: &Path) -> Option<String> {
    let out = git(args, root, BASE_DIVERGENCE_OPTS).await.ok()?;
    Some(js::trim(&out.stdout).to_owned())
}

/// `SHA_RE` (`/^[0-9a-f]{40}$|^[0-9a-f]{64}$/`) on the JS-lower-cased PR
/// head: the lower-cased oid when it is one. No non-ASCII character lower-
/// cases into `[0-9a-f]`, so the input is ASCII hex of either case.
fn pr_head_sha(oid: &str) -> Option<String> {
    ((oid.len() == 40 || oid.len() == 64) && oid.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| oid.to_ascii_lowercase())
}

/// `/^(\d+)\s+(\d+)$/` on `rev-list --left-right --count`'s trimmed output
/// (`\d` ASCII, `\s` JS whitespace): `(ahead, behind)`.
fn left_right_counts(s: &str) -> Option<(f64, f64)> {
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let n = digits(s);
    let rest = &s[n..];
    let gap = rest.len() - rest.trim_start_matches(js::is_whitespace).len();
    let right = &rest[gap..];
    let m = digits(right);
    (n > 0 && gap > 0 && m > 0 && m == right.len())
        .then(|| (js::to_number(&s[..n]), js::to_number(right)))
}

/// `getBaseDivergence(cwd, opts)` (CC 2.1.348): how far the branch is behind
/// / ahead of its base, and whether its open PR has commits to pull, as of
/// the last fetch (this never fetches). `None` outside a work tree, on a
/// detached HEAD, or with no base to compare against.
///
/// The base is the PR's (`pr_base`, when [`is_valid_ref_name`] takes it),
/// else the remote's default (`symbolic-ref --quiet --short
/// refs/remotes/origin/HEAD`, its `origin/` stripped, checked the same way).
/// The counts are `rev-list --left-right --count HEAD...<ref> --` against
/// `origin/<base>` (or a local `<base>`, whichever `rev-parse --verify
/// --quiet <full>^{commit}` finds first), and stay 0 when the branch is the
/// base. The PR has new commits when its head (`pr_head_oid`, a 40 or 64
/// hex SHA, lower-cased; anything else is ignored) is neither HEAD nor in it
/// (`merge-base --is-ancestor <oid> HEAD` exits non-zero: 1, or 128 for a
/// commit this clone doesn't have yet). With no ref found and nothing new to
/// pull, `None`; else `baseRef` falls back to the base's name.
///
/// Every run is [`git`] at the repo root with a 5 s timeout (the root comes
/// from the [`get_repo_root`] probe), best-effort: a failure is a missing
/// answer, never an error. A PR base reaches git as UTF-8 (each lone
/// surrogate U+FFFD, as Node encodes an argv) and comes back in `base` /
/// `baseRef` as given.
pub async fn get_base_divergence(
    cwd: &str,
    opts: BaseDivergenceOpts<'_>,
) -> Option<crate::base_divergence::BaseDivergence> {
    use crate::js_string::lossy;

    let root = get_repo_root(cwd).await?;
    let root = Path::new(&root);
    let branch = quiet_stdout(&["rev-parse", "--abbrev-ref", "HEAD"], root).await?;
    if branch.is_empty() || branch == "HEAD" {
        return None;
    }

    let mut base = opts
        .pr_base
        .filter(|b| is_valid_ref_name(&lossy(b)))
        .map(str::to_owned);
    if base.is_none() {
        // "origin/main" → "main". Set by clone; absent on some repos.
        let args = [
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ];
        let def = quiet_stdout(&args, root).await;
        base = def
            .as_deref()
            .and_then(|d| d.strip_prefix("origin/"))
            .filter(|name| is_valid_ref_name(name))
            .map(str::to_owned);
    }
    let base = base?;

    let mut base_ref = None;
    for (full, short) in [
        (
            format!("refs/remotes/origin/{base}"),
            format!("origin/{base}"),
        ),
        (format!("refs/heads/{base}"), base.clone()),
    ] {
        let probe = lossy(&format!("{full}^{{commit}}")).into_owned();
        let found = quiet_stdout(&["rev-parse", "--verify", "--quiet", &probe], root).await;
        if found.is_some_and(|sha| !sha.is_empty()) {
            base_ref = Some(short);
            break;
        }
    }

    let (mut behind, mut ahead) = (0.0, 0.0);
    if let Some(r) = &base_ref
        && base != branch
    {
        let range = lossy(&format!("HEAD...{r}")).into_owned();
        let counts =
            quiet_stdout(&["rev-list", "--left-right", "--count", &range, "--"], root).await;
        if let Some((a, b)) = counts.as_deref().and_then(left_right_counts) {
            ahead = a;
            behind = b;
        }
    }

    let mut pr_has_new_commits = false;
    if let Some(oid) = opts.pr_head_oid.and_then(pr_head_sha) {
        let head = quiet_stdout(&["rev-parse", "HEAD"], root).await;
        if head.is_some_and(|h| !h.is_empty() && h != oid) {
            // Exit 0: the PR head is already in HEAD. Exit 1: it isn't.
            // Anything else (128: the commit isn't in this clone yet): new too.
            let args = ["merge-base", "--is-ancestor", oid.as_str(), "HEAD"];
            pr_has_new_commits = git(&args, root, BASE_DIVERGENCE_OPTS).await.is_err();
        }
    }

    if base_ref.is_none() && !pr_has_new_commits {
        return None;
    }
    Some(crate::base_divergence::BaseDivergence {
        base_ref: base_ref.unwrap_or_else(|| base.clone()),
        base,
        behind,
        ahead,
        pr_has_new_commits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(path: &str, old: Option<&str>, x: &str, y: &str) -> GitFileChange {
        GitFileChange {
            path: path.into(),
            old_path: old.map(Into::into),
            index: x.into(),
            worktree: y.into(),
            untracked: x == "?" && y == "?",
        }
    }

    #[test]
    fn porcelain_records() {
        assert_eq!(parse_porcelain_v1_z(""), vec![]);
        assert_eq!(
            parse_porcelain_v1_z(" M a\0R  new\0old\0?? d/e f\0 C c\0src\0MM x\0"),
            vec![
                rec("a", None, " ", "M"),
                rec("new", Some("old"), "R", " "),
                rec("d/e f", None, "?", "?"),
                rec("c", Some("src"), " ", "C"),
                rec("x", None, "M", "M"),
            ]
        );
        // Short records are skipped; a trailing rename takes "" or nothing.
        assert_eq!(
            parse_porcelain_v1_z("M \0?? \0 M é\0R  z\0"),
            vec![rec("é", None, " ", "M"), rec("z", Some(""), "R", " ")]
        );
        assert_eq!(parse_porcelain_v1_z("C  z"), vec![rec("z", None, "C", " ")]);
        // Units, not bytes: one astral character is two of the four.
        assert_eq!(
            parse_porcelain_v1_z("?? \u{1f600}"),
            vec![rec("\u{1f600}", None, "?", "?")]
        );
        assert_eq!(parse_porcelain_v1_z("?? "), vec![]);
        // Four bytes but two units: skipped.
        assert_eq!(parse_porcelain_v1_z("M\u{20ac}\0"), vec![]);
        // `?` in one column only isn't untracked.
        assert!(!parse_porcelain_v1_z("?M p")[0].untracked);
        assert!(!parse_porcelain_v1_z("M? p")[0].untracked);
    }

    #[test]
    fn branch_headers() {
        let h = |b: Option<&str>, a: Option<f64>, be: Option<f64>| BranchHeader {
            branch: b.map(Into::into),
            ahead: a,
            behind: be,
        };
        let cases: &[(&str, BranchHeader)] = &[
            ("## main", h(Some("main"), None, None)),
            ("main", h(None, None, None)),
            ("##  main", h(None, None, None)),
            ("## main...origin/main", h(Some("main"), None, None)),
            (
                "## main...origin/main [ahead 1]",
                h(Some("main"), Some(1.0), None),
            ),
            (
                "## main...o/m [ahead 1, behind 22]",
                h(Some("main"), Some(1.0), Some(22.0)),
            ),
            ("## main...o/m [behind 3]", h(Some("main"), None, Some(3.0))),
            ("## main...o/m [gone]", h(Some("main"), None, None)),
            (
                "## main...o/m [ahead x, ahead 007]",
                h(Some("main"), Some(7.0), None),
            ),
            (
                "## main...o/m   [ahead 2]  ",
                h(Some("main"), Some(2.0), None),
            ),
            ("## main [ahead 2]", h(Some("main"), Some(2.0), None)),
            ("## main...o/m [ahead 2] x", h(None, None, None)),
            ("## main...o/m [ahead 2", h(None, None, None)),
            ("## main...o/m []", h(None, None, None)),
            ("## main...o/m[ahead 2]", h(None, None, None)),
            ("## main...", h(None, None, None)),
            ("## main... ", h(None, None, None)),
            ("## main....x", h(Some("main"), None, None)),
            ("## main..x", h(None, None, None)),
            ("## v1.2", h(None, None, None)),
            ("## a[b", h(None, None, None)),
            // `\s+\[`: the bracket needs whitespace before it.
            ("## a[ahead 1]", h(None, None, None)),
            ("## a[b]", h(None, None, None)),
            ("## main  ", h(Some("main"), None, None)),
            ("## ", h(None, None, None)),
            ("##  ", h(None, None, None)),
            ("## \t", h(None, None, None)),
            ("## [x]", h(None, None, None)),
            ("## a...b\u{85}c", h(Some("a"), None, None)),
            ("## a\u{a0}b", h(None, None, None)),
            ("## a\u{85}b", h(Some("a\u{85}b"), None, None)),
            ("## a\u{feff}", h(Some("a"), None, None)),
            ("## a...b\u{a0}c", h(None, None, None)),
            ("## a [x\n] ", h(Some("a"), None, None)),
            ("## HEAD (no branch)", h(None, None, None)),
            ("## HEAD (no branch) x", h(None, None, None)),
            ("## No commits yet on main", h(Some("main"), None, None)),
            ("## No commits yet on v1.0 x", h(Some("v1.0 x"), None, None)),
            ("## No commits yet on ", h(None, None, None)),
            ("## No commits yet on a\u{2028}b", h(None, None, None)),
            ("## No commits yet on a\rb", h(None, None, None)),
            (
                "## No commits yet on a\u{85}b",
                h(Some("a\u{85}b"), None, None),
            ),
            (
                "## main...o/m [ahead 99999999999999999999]",
                h(Some("main"), Some(1e20), None),
            ),
        ];
        for (line, want) in cases {
            assert_eq!(&parse_branch_header(line), want, "{line:?}");
        }
    }

    #[test]
    fn binary_lines() {
        assert!(has_binary_line("Binary files a and b differ"));
        assert!(has_binary_line("x\nBinary files "));
        assert!(has_binary_line("x\rBinary files "));
        assert!(has_binary_line("x\u{2028}Binary files "));
        assert!(has_binary_line("x\u{2029}Binary files "));
        assert!(!has_binary_line("x\u{85}Binary files "));
        assert!(!has_binary_line("+Binary files a"));
        assert!(!has_binary_line("Binary files"));
        assert!(!has_binary_line("binary files a"));
        assert!(has_binary_line("+Binary files x\nBinary files y"));
    }

    #[test]
    fn missing_blob_messages() {
        assert!(is_missing_blob("fatal: Path 'x' DOES NOT EXIST in 'HEAD'"));
        assert!(is_missing_blob(
            "fatal: path 'x' exists on disk, but not in 'HEAD'"
        ));
        assert!(is_missing_blob(
            "git show exited 128: FATAL: PATH 'x' is in the index"
        ));
        assert!(!is_missing_blob("fatal: invalid object name 'x'."));
        assert!(!is_missing_blob("fatal:  path"));
    }

    #[test]
    fn inspect_strings_like_node() {
        // The recorded `util.inspect` forms (node 22).
        assert_eq!(node_inspect_string("a\0b"), "'a\\x00b'");
        assert_eq!(node_inspect_string("it's\0"), "\"it's\\x00\"");
        assert_eq!(node_inspect_string("q\"'\0"), "`q\"'\\x00`");
        assert_eq!(node_inspect_string("q\"'`\0"), "'q\"\\'`\\x00'");
        assert_eq!(node_inspect_string("q\"'${\0"), "'q\"\\'${\\x00'");
        assert_eq!(
            node_inspect_string("\x7f\u{85}\0\t\n\\\u{8}\u{b}\u{c}\r\u{1b}\u{9f}\u{a0}"),
            "'\\x7F\\x85\\x00\\t\\n\\\\\\b\\x0B\\f\\r\\x1B\\x9F\u{a0}'"
        );
        let long = format!("{}\n\0{}", "x".repeat(120), "y\n".repeat(20));
        assert_eq!(
            node_inspect_string(&long),
            format!("'{}\\n' +\n ...", "x".repeat(120))
        );
        let long = format!("\0{}", "z".repeat(200));
        assert_eq!(
            node_inspect_string(&long),
            format!("'\\x00{}...", "z".repeat(123))
        );
        // Up to 76 units it stays one piece (recorded at 62, 76, 77, 124, 125).
        let s = format!("{}\n\0", "a".repeat(74));
        assert_eq!(
            node_inspect_string(&s),
            format!("'{}\\n\\x00'", "a".repeat(74))
        );
        let s = format!("{}\n\0", "a".repeat(75));
        assert_eq!(
            node_inspect_string(&s),
            format!("'{}\\n' +\n  '\\x00'", "a".repeat(75))
        );
        let s = format!("{}\n\0", "a".repeat(122));
        assert_eq!(
            node_inspect_string(&s),
            format!("'{}\\n' +...", "a".repeat(122))
        );
        let s = format!("{}\n\0", "a".repeat(123));
        assert_eq!(
            node_inspect_string(&s),
            format!("'{}\\n' ...", "a".repeat(123))
        );
        // Cut only past 128 units: 122 fill 128 exactly.
        let s = format!("\0{}", "a".repeat(122));
        assert_eq!(
            node_inspect_string(&s),
            format!("'\\x00{}'", "a".repeat(122))
        );
        let s = format!("\0{}", "a".repeat(123));
        assert_eq!(
            node_inspect_string(&s),
            format!("'\\x00{}...", "a".repeat(123))
        );
        let s = format!("{}\n\0", "a".repeat(10));
        assert_eq!(node_inspect_string(&s), "'aaaaaaaaaa\\n\\x00'");
    }

    #[test]
    fn spawn_checks_throw_like_execfile() {
        assert_eq!(
            validate_spawn(&["diff", "--", "a\0b"], None),
            Err(
                "The argument 'args[2]' must be a string without null bytes. Received 'a\\x00b'"
                    .into()
            )
        );
        assert_eq!(
            validate_spawn(&["diff"], Some(Path::new("a\0b"))),
            Err("The property 'options.cwd' must be a string, Uint8Array, or URL without null bytes. Received 'a\\x00b'".into())
        );
        assert_eq!(validate_spawn(&["diff"], Some(Path::new("/tmp"))), Ok(()));
    }

    fn sh(script: &str) -> Vec<&str> {
        vec!["-c", script]
    }

    async fn run_sh(script: &str, timeout_ms: u64, max: usize) -> Run {
        run(
            "/bin/sh",
            &sh(script),
            None,
            None,
            Duration::from_millis(timeout_ms),
            max,
        )
        .await
        .unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn exits_and_messages() {
        let r = run_sh(
            "printf 'out '; printf 'err ' >&2; exit 3",
            5_000,
            MAX_BUFFER,
        )
        .await;
        assert_eq!(
            (r.stdout.as_str(), r.stderr.as_str(), r.exit),
            ("out ", "err ", Exit::Code(3))
        );
        let e = failure_of(&["status", "x"], r).unwrap_err();
        assert_eq!(e.message(), "git status exited 3: out err");
        let ExecError::Failure(f) = e else { panic!() };
        assert_eq!((f.exit_code, f.output().as_str()), (3, "out err"));
        // No output: no colon.
        let r = run_sh("exit 1", 5_000, MAX_BUFFER).await;
        assert_eq!(
            failure_of(&["diff"], r).unwrap_err().message(),
            "git diff exited 1"
        );
        let r = run_sh("printf ' \\n'; exit 0", 5_000, MAX_BUFFER).await;
        assert_eq!(
            failure_of(&["x"], r),
            Ok(GitOutput {
                stdout: " \n".into(),
                stderr: String::new()
            })
        );
        // JS `trim`: a trailing NEL stays.
        let r = run_sh("printf 'x\\302\\205 '; exit 1", 5_000, MAX_BUFFER).await;
        let ExecError::Failure(f) = failure_of(&["log"], r).unwrap_err() else {
            panic!()
        };
        assert_eq!(
            (f.message.as_str(), f.output().as_str()),
            ("git log exited 1: x\u{85}", "x\u{85}")
        );
        // Killed: the signal's name, exit code -1.
        let r = run_sh("printf partial; kill -KILL $$", 5_000, MAX_BUFFER).await;
        assert_eq!(r.exit, Exit::Signal("SIGKILL"));
        let ExecError::Failure(f) = failure_of(&["show"], r).unwrap_err() else {
            panic!()
        };
        assert_eq!(
            (f.message.as_str(), f.exit_code),
            ("git show killed by SIGKILL: partial", -1)
        );
        // A signal Node has no name for (SIGEMT on macOS) reads as exit 0:
        // `close` gives (0, null), recorded with node 22.
        #[cfg(target_os = "macos")]
        {
            let r = run_sh("printf x; kill -EMT $$", 5_000, MAX_BUFFER).await;
            assert_eq!(r.exit, Exit::Code(0));
            assert!(failure_of(&["show"], r).is_ok());
        }
        // Bad bytes decode to U+FFFD, a cut sequence at the end too.
        let r = run_sh("printf 'a\\377b\\342\\202'", 5_000, MAX_BUFFER).await;
        assert_eq!(r.stdout, "a\u{fffd}b\u{fffd}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_terminates() {
        let t0 = std::time::Instant::now();
        let r = run_sh("printf before; exec sleep 30", 1_000, MAX_BUFFER).await;
        // At the timeout, not before it (and well short of twice it).
        let took = t0.elapsed();
        assert!(
            (Duration::from_millis(1_000)..Duration::from_millis(1_900)).contains(&took),
            "{took:?}"
        );
        assert_eq!(
            (r.stdout.as_str(), r.exit, r.overflow),
            ("before", Exit::Signal("SIGTERM"), false)
        );
        assert_eq!(
            failure_of(&["push"], r).unwrap_err().message(),
            "git push killed by SIGTERM: before"
        );
    }

    /// GF1094: a program that ignores SIGTERM is answered for within its limit
    /// plus 2 s, and is gone.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_timeout_ends_a_program_that_ignores_sigterm() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let script = format!(
            "trap '' TERM; echo $$ > '{}'; printf before; i=0; while [ $i -lt 40 ]; do sleep 0.2; i=$((i+1)); done",
            pid_file.display()
        );
        let t0 = std::time::Instant::now();
        let r = run_sh(&script, 1_000, MAX_BUFFER).await;
        let took = t0.elapsed();
        assert!(took < Duration::from_millis(3_500), "{took:?}");
        assert_eq!(
            (r.stdout.as_str(), r.exit),
            ("before", Exit::Signal("SIGKILL"))
        );
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        assert!(!crate::scheduler::pid_alive(pid.trim().parse().unwrap()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn max_buffer_keeps_the_crossing_chunk() {
        // One 100-byte write per chunk, then a stall: the 10th chunk crosses
        // 950 bytes and is kept whole; nothing after it is read.
        let script = "i=0; while [ $i -lt 20 ]; do printf '%0100d' 0; sleep 0.05; i=$((i+1)); done";
        let r = run_sh(script, 10_000, 950).await;
        assert!(r.overflow);
        assert_eq!(r.stdout.len(), 1000, "{}", r.stdout.len());
        assert!(
            matches!(r.exit, Exit::Signal("SIGTERM") | Exit::Signal("SIGPIPE")),
            "{:?}",
            r.exit
        );
        // The streams are closed at the kill: a child that ignores SIGTERM
        // dies of SIGPIPE at its next write (recorded with node 22).
        let script = format!("trap '' TERM; {script}");
        let r = run_sh(&script, 10_000, 950).await;
        assert!(r.overflow);
        assert_eq!((r.stdout.len(), r.exit), (1000, Exit::Signal("SIGPIPE")));
        // A read takes up to 64 KiB, as libuv's: one 64 KiB write arrives as
        // one chunk and is kept whole (node 22 keeps all 65536 too).
        let r = run_sh(
            "dd if=/dev/zero bs=65536 count=1 2>/dev/null; exec sleep 30",
            10_000,
            10,
        )
        .await;
        assert!(r.overflow);
        assert_eq!(r.stdout.len(), 65536);
        // The decoder's tail at EOF is a chunk too: "a" + U+FFFD is 4 bytes.
        let r = run_sh("printf 'a\\342'", 5_000, 2).await;
        assert!(r.overflow);
        assert_eq!(r.stdout, "a\u{fffd}");
        let r = run_sh("printf 'a\\342'", 5_000, 4).await;
        assert!(!r.overflow);
        // stderr counts on its own.
        let r = run_sh("printf '%0100d' 0 >&2; printf '%0100d' 0", 10_000, 150).await;
        assert!(!r.overflow);
        assert_eq!((r.stdout.len(), r.stderr.len()), (100, 100));
        let r = run_sh("printf '%0200d' 0 >&2; exec sleep 30", 10_000, 150).await;
        assert!(r.overflow);
        assert_eq!(r.stderr.len(), 200);
        // Exactly at the limit is fine.
        let r = run_sh("printf '%0150d' 0", 10_000, 150).await;
        assert!(!r.overflow);
        assert_eq!(r.exit, Exit::Code(0));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdin_stays_open_unless_input_is_given() {
        // `cat` would wait forever on an open stdin: the timeout ends it.
        let r = run(
            "/bin/cat",
            &[],
            None,
            None,
            Duration::from_millis(300),
            MAX_BUFFER,
        )
        .await
        .unwrap();
        assert_eq!(r.exit, Exit::Signal("SIGTERM"));
        let r = run(
            "/bin/cat",
            &[],
            None,
            Some("msg\n"),
            Duration::from_secs(10),
            MAX_BUFFER,
        )
        .await
        .unwrap();
        assert_eq!((r.stdout.as_str(), r.exit), ("msg\n", Exit::Code(0)));
        // Node destroys stdin once the child exits: a grandchild still
        // reading it (a hook's background job) gets EOF and lets the run end.
        let r = run_sh(
            "exec 3<&0; (cat <&3 >/dev/null; echo done) & exit 0",
            5_000,
            MAX_BUFFER,
        )
        .await;
        assert_eq!((r.stdout.as_str(), r.exit), ("done\n", Exit::Code(0)));
        // The git wrapper takes it too.
        let dir = tempfile::tempdir().unwrap();
        let out = git(
            &["hash-object", "--stdin"],
            dir.path(),
            GitOpts {
                input: Some("x\n"),
                timeout_ms: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(out.stdout, "587be6b4c3f93f93c489c0111bba5596147a26cb\n");
    }

    /// A script without a shebang runs through `/bin/sh` (its `$0` the
    /// path), as Node's child runs it off Apple: on glibc `std`'s
    /// `posix_spawnp` reports ENOEXEC, and the retry's `execvp` falls back.
    /// On Apple `posix_spawnp` falls back itself (Node reports `spawn
    /// ENOEXEC` there: a listed difference).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_script_without_a_shebang_runs_through_sh() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("no-shebang");
        std::fs::write(&script, "printf '%s|' \"$0\" \"$@\"\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = script.to_str().unwrap();
        let out = run(
            script,
            &["a b", "c"],
            None,
            None,
            Duration::from_secs(5),
            MAX_BUFFER,
        )
        .await
        .unwrap();
        assert_eq!(out.stdout, format!("{script}|a b|c|"));
        assert_eq!(out.exit, Exit::Code(0));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spawn_errors_read_like_node() {
        let e = run(
            "git",
            &["status"],
            Some(Path::new("/nonexistent-claudius-d06")),
            None,
            Duration::from_secs(5),
            MAX_BUFFER,
        )
        .await
        .unwrap_err();
        assert_eq!(e, "spawn git ENOENT");
        // The errnos `spawn()` throws itself (a cwd that is a file: libuv's
        // own PATH walk reports ENOTDIR, where std's `posix_spawnp` says
        // ENOENT; only `getRepoRoot` sees such a cwd, and it swallows both).
        let enotdir = std::io::Error::from_raw_os_error(libc::ENOTDIR);
        assert_eq!(spawn_message("git", &enotdir), "spawn ENOTDIR");
        for errno in [
            libc::EACCES,
            libc::EAGAIN,
            libc::EMFILE,
            libc::ENFILE,
            libc::ENOENT,
        ] {
            let e = std::io::Error::from_raw_os_error(errno);
            assert!(
                spawn_message("git", &e).starts_with("spawn git E"),
                "{errno}"
            );
        }
        assert_eq!(spawn_message("git", &std::io::Error::other("boom")), "boom");
        let e = run(
            "/nonexistent-claudius-git",
            &[],
            None,
            None,
            Duration::from_secs(5),
            MAX_BUFFER,
        )
        .await
        .unwrap_err();
        assert_eq!(e, "spawn /nonexistent-claudius-git ENOENT");
        let e = git(&["diff", "--", "a\0"], Path::new("/"), GitOpts::default())
            .await
            .unwrap_err();
        assert_eq!(
            e,
            ExecError::Thrown(
                "The argument 'args[2]' must be a string without null bytes. Received 'a\\x00'"
                    .into()
            )
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn exec_file_probe_rules() {
        // Exit 0 within the buffer only.
        let ok = run_sh("printf x", 5_000, 1).await;
        assert!(!ok.overflow && ok.exit == Exit::Code(0));
        let over = run_sh("printf xy", 5_000, 1).await;
        assert!(over.overflow);
        assert!(is_git_installed().await);
        let dir = tempfile::tempdir().unwrap();
        // `execFileP`'s 1 MiB default buffer, and exit 0 only (`config
        // --get` of a missing key exits 1).
        let cfg = dir.path().join("big.cfg");
        let mib = 1024 * 1024;
        std::fs::write(
            &cfg,
            format!(
                "[a]\n\tb = {}\n\tc = {}\n",
                "x".repeat(mib),
                "y".repeat(mib - 1)
            ),
        )
        .unwrap();
        let cfg = cfg.display().to_string();
        let get = |key: &'static str| {
            let cfg = cfg.clone();
            async move { exec_file_ok(&["config", "--file", &cfg, "--get", key], None, 5_000).await }
        };
        assert_eq!(get("a.b").await, None);
        assert_eq!(get("a.c").await.map(|s| s.len()), Some(mib));
        assert_eq!(get("a.zz").await, None);
        assert_eq!(get_repo_root(&dir.path().display().to_string()).await, None);
        assert_eq!(get_repo_root("/nonexistent-claudius-d06").await, None);
    }
}
