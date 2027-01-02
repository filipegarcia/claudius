//! Customization previews: port of `lib/server/preview-server.ts` (D15).
//! Each customization gets at most one `next dev` child, run in its
//! `src/` mirror on a port of its own, so the user can browse an isolated
//! copy of their edited Claudius. The state is in memory only, as in TS.
//!
//! [`start_preview`] (`startPreview`): a running (`starting` / `ready`)
//! preview is answered as it is. Otherwise a tracked exited one is dropped,
//! the mirror must be a directory (`customization <id> has no src/ dir`),
//! its `node_modules` is mirrored from the live tree
//! ([`ensure_node_modules_mirror`]), the dev toolchain is completed with
//! `bun install` when it is missing ([`ensure_mirror_deps`]), what an
//! earlier preview of it left running is ended ([`end_leftovers`]), the
//! first free port of the range is taken ([`pick_free_port`]: `no free port
//! in S-E`), and `<src>/node_modules/.bin/next dev -p <port> --hostname 127.0.0.1`
//! is spawned with the scrubbed env of [`build_preview_env`]. The answer is
//! the state right after the spawn: `starting`, the pid (`null` when the spawn
//! failed with an errno Node reports after the fact; the `error` lands right
//! after), the `[deps]` line if any. Other spawn errors (`spawn ENOTDIR`) are
//! thrown.
//!
//! Like Node's `data` handlers, each 64 KiB read of stdout / stderr is
//! decoded on its own (lossy UTF-8) and split on `\r?\n`, empty lines
//! dropped, the newest 200 kept; a line matching
//! `/\b(ready|started server|listening)\b/i` turns `starting` into `ready`.
//! The exit makes it `exited` with Node's `exitCode` / `exitSignal` and an
//! `[exit] code=… signal=…` line.
//!
//! [`stop_preview`] sends SIGTERM and answers the state of that moment. TS
//! arms a 5 s SIGKILL only for a child whose SIGTERM failed, i.e. one that
//! is already gone (`child.killed` is set by any delivered signal), and
//! Node's `kill()` on it does nothing, so there is no SIGKILL here: a child
//! that ignores SIGTERM keeps running, as in TS. [`restart_preview`] stops a
//! running one, waits 600 ms, ends what is left of it and of older previews
//! in the whole range, and starts afresh.
//!
//! Differences, on purpose:
//! * only a preview's own leftover is ended ([`is_leftover`]). TS asks `lsof`
//!   for the pids on a port in a way that lists every program listening on
//!   any TCP port, and kills them all (GF225). Another program on a port of
//!   the range keeps it, and the preview takes the next one: the probe also
//!   looks at the loopback addresses, which TS's misses on macOS;
//! * a preview gets a `CLAUDIUS_LIVE_SOURCE` that names no folder
//!   ([`LIVE_GUARD`]). It is a whole Claudius run in its own mirror, so
//!   without that its live source is the mirror: a publish, revert or sync
//!   in it would write over the customization (GF439, GF804);
//! * a restart SIGKILLs a preview that ignored its SIGTERM;
//! * starts and restarts run one at a time. TS can interleave two at their
//!   `await`s and spawn twice for one customization (or on one port);
//! * the port this server listens on ([`reserve_port`]), and that of the Next
//!   it sends pages to ([`reserve_ui_port`]), are never offered.
//!   The front door's default (3100) is inside the preview range, and the
//!   TS probe (a dual-stack bind on `::`) can't see a listener on
//!   `127.0.0.1`, so a preview would take the UI's own port and answer
//!   `localhost` there;
//! * [`shutdown`] SIGTERMs every live child, previews replaced by a restart
//!   included, and SIGKILLs those still alive 3 s later. TS SIGTERMs only
//!   the tracked ones at exit and leaves the rest;
//! * `bun install` doesn't block the server (TS runs it with `spawnSync`);
//! * `CLAUDIUS_PREVIEW_PORTS=S-E` ([`PORTS_ENV`]) replaces the 3100-3199
//!   range (tests run on a free block).
//!
//! Path safety: every file-system call and the spawn check that the target
//! is strictly inside the customizations root; the route answers 403 for
//! an id whose mirror is not, before anything runs.

use std::collections::HashMap;
use std::ffi::OsString;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{anyhow, bail};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::TcpSocket;
use tokio::sync::{mpsc, oneshot};

use crate::customization_bootstrap::ensure_node_modules_mirror;
use crate::customizations::Store;
use crate::exec_file::{ExecFileOptions, exec_file};
use crate::{node_fs, node_path, now_ms, preview_runtime};

/// `PORT_START` / `PORT_END`.
pub const PORT_START: u16 = 3100;
pub const PORT_END: u16 = 3199;
/// Replaces the port range: `S-E` (Rust-only, for tests).
pub const PORTS_ENV: &str = "CLAUDIUS_PREVIEW_PORTS";
/// `LOG_TAIL_MAX`.
const LOG_TAIL_MAX: usize = 200;
/// libuv reads a pipe 64 KiB at a time.
const READ_CHUNK: usize = 64 * 1024;
/// `spawnSync`'s `timeout` for `bun install`, and its default `maxBuffer`
/// (stdout and stderr together).
const BUN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const SPAWN_SYNC_MAX_BUFFER: usize = 1024 * 1024;
/// The pause before a squatter's SIGKILL, and restart's after its stop.
const SQUAT_GRACE: Duration = Duration::from_millis(800);
const RESTART_GRACE: Duration = Duration::from_millis(600);
/// How long [`shutdown`] waits after SIGTERM before SIGKILL.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
/// `lsof`'s `timeout`.
const LSOF_TIMEOUT_MS: u64 = 3_000;
/// The file in a customization's folder that its preview has for a live
/// source: every read or write below it fails (`ENOTDIR`) and names it.
pub const LIVE_GUARD: &str = "do-this-in-your-main-Claudius";

/// `ensureMirrorDeps`'s answer without a `bun`.
pub const NO_BUN: &str =
    "cannot complete preview dependencies: no `bun` found (install bun or run from source)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Starting,
    Ready,
    Exited,
    Error,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Starting => "starting",
            Status::Ready => "ready",
            Status::Exited => "exited",
            Status::Error => "error",
        }
    }

    fn running(self) -> bool {
        matches!(self, Status::Starting | Status::Ready)
    }
}

/// A request to the child's watcher: send `.0`, answer whether it went.
struct Signal(i32, oneshot::Sender<bool>);

#[derive(Debug)]
struct Entry {
    customization_id: String,
    port: u16,
    /// `child.pid`: kept after the exit, as Node keeps it.
    pid: Option<u32>,
    status: Status,
    started_at: i64,
    logs: Vec<String>,
    exit_code: Option<i32>,
    exit_signal: Option<&'static str>,
    error_message: Option<String>,
    /// To the watcher that owns the child (signals go through it, so none
    /// reaches a pid after it was reaped).
    signals: Option<mpsc::UnboundedSender<Signal>>,
}

impl Entry {
    /// `snapshot(e, id)`: `errorMessage` only when set.
    fn snapshot(&self) -> Value {
        let mut m = Map::new();
        m.insert("customizationId".into(), json!(self.customization_id));
        m.insert("status".into(), json!(self.status.as_str()));
        m.insert("port".into(), json!(self.port));
        m.insert("pid".into(), json!(self.pid));
        m.insert("startedAt".into(), json!(self.started_at));
        m.insert("exitCode".into(), json!(self.exit_code));
        m.insert("exitSignal".into(), json!(self.exit_signal));
        if let Some(e) = &self.error_message {
            m.insert("errorMessage".into(), json!(e));
        }
        m.insert("logs".into(), json!(self.logs));
        Value::Object(m)
    }

    /// The child's `exit` handler.
    fn exit(&mut self, (code, signal): (Option<i32>, Option<&'static str>)) {
        self.status = Status::Exited;
        self.exit_code = code;
        self.exit_signal = signal;
        let code = code.map_or_else(|| "null".to_owned(), |c| c.to_string());
        self.push_log(&format!(
            "[exit] code={code} signal={}",
            signal.unwrap_or("-")
        ));
    }

    /// `pushLog(e, chunk)`.
    fn push_log(&mut self, chunk: &str) {
        for line in chunk.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.is_empty() {
                continue;
            }
            self.logs.push(line.to_owned());
            if self.logs.len() > LOG_TAIL_MAX {
                let extra = self.logs.len() - LOG_TAIL_MAX;
                self.logs.drain(..extra);
            }
            if self.status == Status::Starting && is_ready_line(line) {
                self.status = Status::Ready;
            }
        }
    }
}

/// `/\b(ready|started server|listening)\b/i.test(line)`. Without the `u`
/// flag `\w` is ASCII and `i` folds only ASCII letters here (a non-ASCII
/// character never canonicalizes to an ASCII one), so bytes will do.
fn is_ready_line(line: &str) -> bool {
    const WORDS: [&str; 3] = ["ready", "started server", "listening"];
    let b = line.as_bytes();
    let word = |i: usize| {
        b.get(i)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
    };
    (0..b.len()).any(|i| {
        (i == 0 || !word(i - 1))
            && WORDS.iter().any(|w| {
                let end = i + w.len();
                end <= b.len() && b[i..end].eq_ignore_ascii_case(w.as_bytes()) && !word(end)
            })
    })
}

/// `snapshot(undefined, id)`.
fn blank(customization_id: &str) -> Value {
    json!({
        "customizationId": customization_id,
        "status": "exited",
        "port": null,
        "pid": null,
        "startedAt": null,
        "exitCode": null,
        "exitSignal": null,
        "logs": [],
    })
}

type Shared = Arc<Mutex<Entry>>;

/// The previews by customization id (`globalThis.__claudiusPreviewEntries`).
static ENTRIES: LazyLock<Mutex<HashMap<String, Shared>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Every entry whose child may still run, tracked or not (for [`shutdown`]).
static SPAWNED: Mutex<Vec<Shared>> = Mutex::new(Vec::new());
/// Set, under [`SPAWNED`]'s lock, once this server stops.
static REFUSED: AtomicBool = AtomicBool::new(false);
/// Starts and restarts, one at a time.
static OPS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// The port this server listens on; 0 for none.
static RESERVED: AtomicU16 = AtomicU16::new(0);
/// The port of the Next it sends pages to; 0 for none.
static RESERVED_UI: AtomicU16 = AtomicU16::new(0);

fn guard<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Never offer `port` to a preview: the server's own (see the module doc).
pub fn reserve_port(port: u16) {
    RESERVED.store(port, Ordering::SeqCst);
}

/// Never offer `port` to a preview: the Next this server sends pages to
/// listens there, or will.
pub fn reserve_ui_port(port: u16) {
    RESERVED_UI.store(port, Ordering::SeqCst);
}

/// The preview port range: [`PORTS_ENV`] when it is a valid `S-E`, else
/// 3100-3199. Read once.
fn port_range() -> (u16, u16) {
    static RANGE: LazyLock<(u16, u16)> = LazyLock::new(|| {
        std::env::var(PORTS_ENV)
            .ok()
            .and_then(|v| parse_range(&v))
            .unwrap_or((PORT_START, PORT_END))
    });
    *RANGE
}

fn parse_range(v: &str) -> Option<(u16, u16)> {
    let (a, b) = v.split_once('-')?;
    let (a, b): (u16, u16) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a >= 1 && a <= b).then_some((a, b))
}

/// `getPreviewState(id)`.
pub fn get_preview_state(customization_id: &str) -> Value {
    match guard(&ENTRIES).get(customization_id).cloned() {
        Some(e) => guard(&e).snapshot(),
        None => blank(customization_id),
    }
}

// ---- ports and squatters ---------------------------------------------------------

/// `isPortFree(port)`: `listen({port})` with no host. Node binds `::`
/// (dual-stack) with `SO_REUSEADDR`, falls back to `0.0.0.0` when that bind
/// fails, then listens (backlog 511); any error is "taken". On macOS that
/// passes over a listener on a loopback address, so those are tried too.
async fn is_port_free(port: u16) -> bool {
    let listen = |addr: SocketAddr| -> std::io::Result<()> {
        let s = if addr.is_ipv6() {
            TcpSocket::new_v6()?
        } else {
            TcpSocket::new_v4()?
        };
        s.set_reuseaddr(true)?;
        s.bind(addr)?;
        s.listen(511).map(drop)
    };
    if listen(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port))).is_err()
        && listen(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))).is_err()
    {
        return false;
    }
    listen(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).is_ok()
        // A machine without IPv6 has no `::1`.
        && listen(SocketAddr::from((Ipv6Addr::LOCALHOST, port)))
            .map_or_else(|e| e.kind() != std::io::ErrorKind::AddrInUse, |()| true)
}

/// `pickFreePort()`: the first free port of the range.
async fn pick_free_port() -> anyhow::Result<u16> {
    let (start, end) = port_range();
    pick_free_port_of(start, end).await
}

async fn pick_free_port_of(start: u16, end: u16) -> anyhow::Result<u16> {
    let reserved = [&RESERVED, &RESERVED_UI].map(|p| p.load(Ordering::SeqCst));
    for p in start..=end {
        if !reserved.contains(&p) && is_port_free(p).await {
            return Ok(p);
        }
    }
    bail!("no free port in {start}-{end}")
}

/// What a command prints; nothing when it fails.
async fn output_of(file: &str, args: &[&str]) -> String {
    let opts = ExecFileOptions {
        timeout_ms: LSOF_TIMEOUT_MS,
        ..ExecFileOptions::default()
    };
    exec_file(file, args, opts)
        .await
        .map_or_else(|_| String::new(), |out| out.stdout)
}

/// The pids that listen on a TCP port of `ports` (`3100` or `3100-3199`).
/// Just one `-i`: `lsof` lists what matches any of them.
async fn pids_on(ports: &str) -> Vec<u32> {
    let filter = format!("-iTCP:{ports}");
    output_of("lsof", &["-nP", &filter, "-sTCP:LISTEN", "-t"])
        .await
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .filter(|pid| *pid > 1)
        .collect()
}

/// Whether a command line is a `next`: `next-server (v16)`, or
/// `node <src>/node_modules/.bin/next dev -p 3100`.
fn runs_next(command: &str) -> bool {
    command.split_whitespace().take(2).any(|word| {
        let name = word.rsplit('/').next().unwrap_or(word);
        !word.starts_with('-') && name.contains("next")
    })
}

/// Whether `pid` is what a preview of a customization below `root` (of the
/// one `id`, if given) left behind: a `next` that runs in such a mirror, and
/// whose starter is gone. One that a Claudius or a shell still runs has a
/// parent, and this Claudius's own are known: its pid may be 1.
async fn is_leftover(root: &str, id: Option<&str>, pid: u32) -> bool {
    let Ok(root) = std::fs::canonicalize(root) else {
        return false;
    };
    let ours: Vec<u32> = guard(&SPAWNED)
        .iter()
        .map(|e| guard(e))
        .filter(|e| e.status.running())
        .filter_map(|e| e.pid)
        .collect();
    let mut pid = pid;
    // `next dev` is a few processes deep.
    for _ in 0..8 {
        if ours.contains(&pid) {
            return false;
        }
        let of = pid.to_string();
        let cwd = output_of("lsof", &["-a", "-p", &of, "-d", "cwd", "-Fn"]).await;
        let in_mirror = cwd.lines().any(|l| {
            let at = l.strip_prefix('n').map(std::path::Path::new);
            at.is_some_and(|p| {
                let dir = p.parent();
                p.file_name().is_some_and(|n| n == "src")
                    && dir.and_then(std::path::Path::parent) == Some(&root)
                    && id.is_none_or(|id| dir.and_then(|d| d.file_name()) == Some(id.as_ref()))
            })
        });
        let ps = output_of("ps", &["-o", "ppid=,command=", "-p", &of]).await;
        let line = ps.trim();
        let (ppid, command) = line.split_once(' ').unwrap_or((line, ""));
        if !in_mirror || !runs_next(command) {
            return false;
        }
        match ppid.parse::<u32>() {
            Ok(1) => return true,
            Ok(parent) if parent > 1 => pid = parent,
            _ => return false,
        }
    }
    false
}

/// `process.kill(pid, sig)` returning instead of throwing: a pid that isn't
/// an int32 throws `ERR_INVALID_ARG_TYPE`, a failed `kill(2)` its errno.
#[cfg(unix)]
fn kill_pid(pid: f64, sig: i32) -> bool {
    let p = pid as i32;
    if f64::from(p) != pid {
        return false;
    }
    // SAFETY: kill(2) with a positive pid only signals that process.
    unsafe { libc::kill(p, sig) == 0 }
}

#[cfg(not(unix))]
fn kill_pid(_pid: f64, _sig: i32) -> bool {
    false
}

#[cfg(unix)]
const SIGTERM: i32 = libc::SIGTERM;
#[cfg(unix)]
const SIGKILL: i32 = libc::SIGKILL;
#[cfg(not(unix))]
const SIGTERM: i32 = 15;
#[cfg(not(unix))]
const SIGKILL: i32 = 9;

/// End the previews' leftovers ([`is_leftover`]) in the port range: SIGTERM,
/// and 800 ms later SIGKILL for any that still listens there.
async fn end_leftovers(root: &str, id: Option<&str>) {
    let (start, end) = port_range();
    let ports = &format!("{start}-{end}");
    let mut asked = Vec::new();
    for pid in pids_on(ports).await {
        if is_leftover(root, id, pid).await && kill_pid(f64::from(pid), SIGTERM) {
            asked.push(pid);
        }
    }
    if asked.is_empty() {
        return;
    }
    tokio::time::sleep(SQUAT_GRACE).await;
    for pid in pids_on(ports).await {
        if asked.contains(&pid) && is_leftover(root, id, pid).await {
            kill_pid(f64::from(pid), SIGKILL);
        }
    }
}

// ---- the child's runtime and env -------------------------------------------------

fn exists(p: &str) -> bool {
    std::fs::metadata(p).is_ok()
}

/// `resolveNodeDir()` for this process: the packaged app's downloaded node
/// ([`preview_runtime`]), else [`resolve_node_dir_in`].
fn resolve_node_dir() -> Option<String> {
    if let Some(node) = preview_runtime::downloaded("node") {
        return Some(node_path::dirname(&node));
    }
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let path = std::env::var_os("PATH").map(|v| v.to_string_lossy().into_owned());
    resolve_node_dir_in(exe.as_deref(), path.as_deref(), exists)
}

/// `resolveNodeDir()` over a `process.execPath`, `PATH` and `existsSync`:
/// the exec path's dir when its name starts with `node` (any case), else
/// the first `PATH` entry (as written) holding a `node`, else the first of
/// `/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin` that does.
pub fn resolve_node_dir_in(
    exec_path: Option<&str>,
    path: Option<&str>,
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    if let Some(exe) = exec_path
        && node_path::basename(exe).to_lowercase().starts_with("node")
    {
        return Some(node_path::dirname(exe));
    }
    let on_path = path.unwrap_or("").split(':');
    let fixed = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];
    on_path
        .chain(fixed)
        .find(|dir| !dir.is_empty() && exists(&node_path::join(&[dir, "node"])))
        .map(str::to_owned)
}

/// `resolveBun()` over `HOME`, `PATH` and `existsSync`:
/// `$HOME/.bun/bin/bun`, else `<dir>/bun` for the first `PATH` entry that
/// has one (joined, so normalized).
pub fn resolve_bun_in(
    home: Option<&str>,
    path: Option<&str>,
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    let home = home.unwrap_or("");
    if !home.is_empty() {
        let bun = node_path::join(&[home, ".bun", "bin", "bun"]);
        if exists(&bun) {
            return Some(bun);
        }
    }
    path.unwrap_or("")
        .split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| node_path::join(&[dir, "bun"]))
        .find(|bun| exists(bun))
}

/// `buildPreviewEnv(port)`: this process's env without `__NEXT_PRIVATE_*`,
/// `TURBOPACK`, `CLAUDIUS_PACKAGED`, `CLAUDIUS_ELECTRON`,
/// `NEXT_DEPLOYMENT_ID` and [`crate::host_env::SERVER_ONLY_ENV_KEYS`], with
/// `NODE_ENV=development`, `NEXT_TELEMETRY_DISABLED=1`, `PORT=<port>`,
/// `CLAUDIUS_SCHEDULER_DISABLED=1`, and a `node` dir first on `PATH`.
pub fn build_preview_env(port: u16) -> Vec<(OsString, OsString)> {
    build_preview_env_from(std::env::vars_os(), port, resolve_node_dir())
}

fn build_preview_env_from(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    port: u16,
    node_dir: Option<String>,
) -> Vec<(OsString, OsString)> {
    const DROPPED: [&str; 4] = [
        "TURBOPACK",
        "CLAUDIUS_PACKAGED",
        "CLAUDIUS_ELECTRON",
        "NEXT_DEPLOYMENT_ID",
    ];
    let mut env: Vec<(OsString, OsString)> = vars
        .into_iter()
        .filter(|(k, _)| {
            let k = k.to_string_lossy();
            !k.starts_with("__NEXT_PRIVATE_")
                && !DROPPED.contains(&k.as_ref())
                && !crate::host_env::SERVER_ONLY_ENV_KEYS.contains(&k.as_ref())
        })
        .collect();
    let path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.to_string_lossy().into_owned());
    let mut set = |key: &str, value: String| match env.iter().position(|(k, _)| k == key) {
        Some(i) => env[i].1 = value.into(),
        None => env.push((key.into(), value.into())),
    };
    set("NODE_ENV", "development".into());
    set("NEXT_TELEMETRY_DISABLED", "1".into());
    set("PORT", port.to_string());
    set("CLAUDIUS_SCHEDULER_DISABLED", "1".into());
    if let Some(dir) = node_dir {
        set(
            "PATH",
            match path.as_deref() {
                Some(p) if !p.is_empty() => format!("{dir}:{p}"),
                _ => dir,
            },
        );
    }
    env
}

/// What `spawnSync` gives back: `status` (`null` after a signal, a kill or
/// a failed spawn) and the bytes of each stream.
struct SyncRun {
    status: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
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

/// Signal our own child, if it hasn't been reaped yet.
#[cfg(unix)]
fn signal_child(child: &tokio::process::Child, sig: i32) -> bool {
    child
        .id()
        .and_then(|pid| i32::try_from(pid).ok())
        // SAFETY: the child is ours and not reaped (`id()` is `Some`).
        .is_some_and(|pid| unsafe { libc::kill(pid, sig) } == 0)
}

#[cfg(not(unix))]
fn signal_child(_child: &tokio::process::Child, _sig: i32) -> bool {
    false
}

/// `spawnSync(file, args, {cwd, env, stdio: ["ignore", "pipe", "pipe"],
/// timeout})` without blocking: past the timeout, or past 1 MiB of output
/// in all (the chunk that crossed kept), the child gets SIGTERM and its
/// pipes are closed; it is still waited for.
async fn spawn_sync(
    file: &str,
    args: &[&str],
    cwd: &str,
    env: Vec<(OsString, OsString)>,
    timeout: Duration,
) -> SyncRun {
    let mut cmd = tokio::process::Command::new(file);
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = crate::git::spawn_like_libuv(&mut cmd) else {
        return SyncRun {
            status: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
    };
    let (mut so, mut se) = (child.stdout.take(), child.stderr.take());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let (mut ob, mut eb) = (vec![0u8; READ_CHUNK], vec![0u8; READ_CHUNK]);
    let mut exit: Option<std::io::Result<ExitStatus>> = None;
    let mut killed = false;
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    while so.is_some() || se.is_some() || exit.is_none() {
        tokio::select! {
            biased;
            r = read_some(&mut so, &mut ob), if so.is_some() => match r {
                Ok(n) if n > 0 => stdout.extend_from_slice(&ob[..n]),
                _ => so = None,
            },
            r = read_some(&mut se, &mut eb), if se.is_some() => match r {
                Ok(n) if n > 0 => stderr.extend_from_slice(&eb[..n]),
                _ => se = None,
            },
            st = child.wait(), if exit.is_none() => exit = Some(st),
            () = &mut deadline, if !killed => killed = true,
        }
        if !killed && stdout.len() + stderr.len() > SPAWN_SYNC_MAX_BUFFER {
            killed = true;
        }
        if killed && (so.is_some() || se.is_some()) {
            if exit.is_none() {
                signal_child(&child, SIGTERM);
            }
            (so, se) = (None, None);
        }
    }
    let status = match exit {
        Some(Ok(s)) => exit_of(s).0.filter(|_| !signaled(s)),
        _ => None,
    };
    SyncRun {
        status,
        stdout,
        stderr,
    }
}

#[cfg(unix)]
fn signaled(s: ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    s.signal().is_some()
}

#[cfg(not(unix))]
fn signaled(_s: ExitStatus) -> bool {
    false
}

/// Node's `exit` arguments: `(code, null)`, or `(null, "SIG…")`; a signal
/// Node has no name for reads `(0, null)`.
#[cfg(unix)]
fn exit_of(s: ExitStatus) -> (Option<i32>, Option<&'static str>) {
    use std::os::unix::process::ExitStatusExt;
    match (s.code(), s.signal()) {
        (Some(c), _) => (Some(c), None),
        (None, Some(sig)) => match claudius_agent::signal_name(sig) {
            Some(name) => (None, Some(name)),
            None => (Some(0), None),
        },
        (None, None) => (None, None),
    }
}

#[cfg(not(unix))]
fn exit_of(s: ExitStatus) -> (Option<i32>, Option<&'static str>) {
    (s.code(), None)
}

/// `ensureMirrorDeps(srcDir)`: nothing when the mirror has the dev
/// toolchain (`next/dist/cli/next-dev.js` and `@tailwindcss/postcss`);
/// else, with a `bun`, remove the packages the packaged app ships stripped
/// (`next`, `react`, `react-dom`, `scheduler`, `.bin`) and `bun install`
/// in the mirror. The lines for the log; an error when a runtime can't be
/// downloaded.
async fn ensure_mirror_deps(root: &str, src_dir: &str) -> anyhow::Result<Vec<String>> {
    let base = format!("{root}/");
    let nm = node_path::join(&[src_dir, "node_modules"]);
    let cli = node_path::resolve(&[&nm, "next", "dist", "cli", "next-dev.js"]);
    let postcss = node_path::resolve(&[&nm, "@tailwindcss", "postcss"]);
    if !cli.starts_with(&base) || !postcss.starts_with(&base) {
        return Ok(vec![]);
    }
    // A packaged app first downloads the runtimes it needs.
    let mut lines = Vec::from_iter(preview_runtime::ensure("node").await?);
    if exists(&cli) && exists(&postcss) {
        return Ok(lines);
    }
    lines.extend(preview_runtime::ensure("bun").await?);
    let home = std::env::var_os("HOME").map(|v| v.to_string_lossy().into_owned());
    let path = std::env::var_os("PATH").map(|v| v.to_string_lossy().into_owned());
    let Some(bun) = preview_runtime::downloaded("bun")
        .or_else(|| resolve_bun_in(home.as_deref(), path.as_deref(), exists))
    else {
        lines.push(NO_BUN.to_owned());
        return Ok(lines);
    };
    for p in ["next", "react", "react-dom", "scheduler", ".bin"] {
        let target = node_path::resolve(&[&nm, p]);
        if !target.starts_with(&base) {
            continue;
        }
        // Best-effort, as the TS `try { rmSync } catch {}`.
        let _ = node_fs::rm_recursive_force(&target);
    }
    let cwd = node_path::resolve(&[src_dir]);
    if !cwd.starts_with(&base) {
        return Ok(lines);
    }
    let res = spawn_sync(&bun, &["install"], &cwd, build_preview_env(0), BUN_TIMEOUT).await;
    if res.status != Some(0) {
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        );
        let output: Vec<&str> = text
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .filter(|l| !l.is_empty())
            .collect();
        let tail = output[output.len().saturating_sub(3)..].join(" | ");
        let code = res
            .status
            .map_or_else(|| "null".to_owned(), |c| c.to_string());
        lines.push(format!("bun install failed (code {code}): {tail}"));
        return Ok(lines);
    }
    lines.push("installed preview dependencies".to_owned());
    Ok(lines)
}

// ---- start / stop / restart -------------------------------------------------------

/// `startPreview(id)` for the customization store `store`, mirroring
/// `node_modules` from the live source dir `live`. Throws the TS errors
/// (their `message` is the 500's `error`). Needs a tokio runtime.
pub async fn start_preview(
    store: &Store,
    live: &str,
    customization_id: &str,
) -> anyhow::Result<Value> {
    let _ops = OPS.lock().await;
    start_locked(store, live, customization_id).await
}

async fn start_locked(store: &Store, live: &str, customization_id: &str) -> anyhow::Result<Value> {
    let existing = guard(&ENTRIES).get(customization_id).cloned();
    if let Some(e) = &existing {
        let e = guard(e);
        if e.status.running() {
            return Ok(e.snapshot());
        }
    }
    // A tracked exited run is dropped, so a fresh log buffer starts clean.
    if existing.is_some() {
        guard(&ENTRIES).remove(customization_id);
    }
    let base = format!("{}/", store.root());
    let src_dir = store.customization_src_dir(customization_id);
    let src = node_path::resolve(&[&src_dir]);
    if !src.starts_with(&base) {
        bail!("path outside allowed root");
    }
    if !std::fs::metadata(&src).is_ok_and(|m| m.is_dir()) {
        bail!("customization {customization_id} has no src/ dir");
    }
    // Self-heal an older bootstrap's `node_modules` symlink (or a missing one).
    let (l, s) = (live.to_owned(), src_dir.clone());
    tokio::task::spawn_blocking(move || ensure_node_modules_mirror(&l, &s))
        .await
        .map_err(|e| anyhow!("{e}"))?
        .map_err(|e| anyhow!(e.message))?;
    let dep_msgs = ensure_mirror_deps(store.root(), &src_dir).await?;
    // Also after a Claudius that crashed, which left no entry.
    end_leftovers(store.root(), Some(customization_id)).await;
    let port = pick_free_port().await?;

    let next_bin = node_path::join(&[&src_dir, "node_modules", ".bin", "next"]);
    if !node_path::resolve(&[&next_bin]).starts_with(&base) {
        bail!("path outside allowed root");
    }
    let guard_file = node_path::join(&[&store.customization_dir(customization_id), LIVE_GUARD]);
    if !node_path::resolve(&[&guard_file]).starts_with(&base) {
        bail!("path outside allowed root");
    }
    // It has to be a file: below a missing path a publish makes the folders.
    if !std::fs::metadata(&guard_file).is_ok_and(|m| m.is_file()) {
        node_fs::write_file(
            &guard_file,
            "A preview's own publish, revert and sync stop at this file. Do them in your main Claudius.\n",
            0o666,
        )
        .map_err(|e| anyhow!(e.message))?;
    }
    let mut env = build_preview_env(port);
    env.retain(|(k, _)| k != "CLAUDIUS_LIVE_SOURCE");
    env.push(("CLAUDIUS_LIVE_SOURCE".into(), guard_file.into()));
    let mut cmd = tokio::process::Command::new(&next_bin);
    // Loopback only: a preview is a full Claudius (filesystem + shell access) and
    // its link is `http://localhost:<port>`, which never needs another interface.
    cmd.args(["dev", "-p", &port.to_string(), "--hostname", "127.0.0.1"])
        .current_dir(&src)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Held to the child's entry below, so a stop finds every preview or
    // comes first.
    let mut all = guard(&SPAWNED);
    if REFUSED.load(Ordering::SeqCst) {
        bail!("Claudius is shutting down");
    }
    let spawned = crate::git::spawn_like_libuv(&mut cmd);
    if let Err(e) = &spawned
        && !matches!(
            claudius_agent::binary::node_error_code(e).as_deref(),
            Some("EACCES" | "EAGAIN" | "EMFILE" | "ENFILE" | "ENOENT")
        )
    {
        bail!(crate::git::spawn_message(&next_bin, e));
    }
    let (tx, rx) = mpsc::unbounded_channel();
    let entry: Shared = Arc::new(Mutex::new(Entry {
        customization_id: customization_id.to_owned(),
        port,
        pid: spawned.as_ref().ok().and_then(tokio::process::Child::id),
        status: Status::Starting,
        started_at: now_ms(),
        logs: Vec::new(),
        exit_code: None,
        exit_signal: None,
        error_message: None,
        signals: Some(tx),
    }));
    if spawned.is_ok() {
        all.retain(|e| guard(e).status.running());
        all.push(entry.clone());
    }
    drop(all);
    guard(&ENTRIES).insert(customization_id.to_owned(), entry.clone());
    for m in dep_msgs {
        guard(&entry).push_log(&format!("[deps] {m}"));
    }
    let state = guard(&entry).snapshot();
    match spawned {
        Ok(child) => {
            tokio::spawn(watch(child, entry, rx));
        }
        // The child's `error` event, a tick after the call returned.
        Err(e) => {
            let message = crate::git::spawn_message(&next_bin, &e);
            let mut e = guard(&entry);
            e.status = Status::Error;
            e.error_message = Some(message.clone());
            e.push_log(&format!("[spawn error] {message}"));
        }
    }
    Ok(state)
}

/// How long an exit waits for the output written before it: tokio can report
/// it before it has seen the pipes become readable. Not until they close,
/// since a process the child started can keep them open.
const EXIT_DRAIN: Duration = Duration::from_millis(100);

/// The child's `data` and `exit` handlers, and the signals sent to it,
/// until both pipes close and it is reaped. `biased`, as in
/// [`crate::customization_build`]: stdout before stderr, and the exit is
/// logged once both pipes closed, or [`EXIT_DRAIN`] after it.
async fn watch(
    mut child: tokio::process::Child,
    entry: Shared,
    mut signals: mpsc::UnboundedReceiver<Signal>,
) {
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let (mut ob, mut eb) = (vec![0u8; READ_CHUNK], vec![0u8; READ_CHUNK]);
    let mut exited = false;
    let mut ended = None;
    let drain = tokio::time::sleep(EXIT_DRAIN);
    tokio::pin!(drain);
    while stdout.is_some() || stderr.is_some() || !exited {
        tokio::select! {
            biased;
            r = read_some(&mut stdout, &mut ob), if stdout.is_some() => match r {
                Ok(n) if n > 0 => guard(&entry).push_log(&String::from_utf8_lossy(&ob[..n])),
                _ => stdout = None,
            },
            r = read_some(&mut stderr, &mut eb), if stderr.is_some() => match r {
                Ok(n) if n > 0 => guard(&entry).push_log(&String::from_utf8_lossy(&eb[..n])),
                _ => stderr = None,
            },
            Some(Signal(sig, done)) = signals.recv() => {
                let _ = done.send(signal_child(&child, sig));
            }
            status = child.wait(), if !exited => {
                exited = true;
                ended = Some(status.map_or((None, None), exit_of));
                drain.as_mut().reset(tokio::time::Instant::now() + EXIT_DRAIN);
            }
            // The timer only fires after the pipes were looked at again.
            () = &mut drain, if ended.is_some() => {
                if let Some(exit) = ended.take() {
                    guard(&entry).exit(exit);
                }
            }
        }
    }
    if let Some(exit) = ended {
        guard(&entry).exit(exit);
    }
}

/// Send `sig` to the entry's child through its watcher; whether it went.
async fn send_signal(entry: &Shared, sig: i32) -> bool {
    let Some(tx) = guard(entry).signals.clone() else {
        return false;
    };
    let (done, went) = oneshot::channel();
    if tx.send(Signal(sig, done)).is_err() {
        return false;
    }
    went.await.unwrap_or(false)
}

/// `stopPreview(id)`: SIGTERM a running preview; the state as it was.
pub async fn stop_preview(customization_id: &str) -> Value {
    let Some(entry) = guard(&ENTRIES).get(customization_id).cloned() else {
        return blank(customization_id);
    };
    let (state, running) = {
        let e = guard(&entry);
        (e.snapshot(), e.status.running())
    };
    if running {
        send_signal(&entry, SIGTERM).await;
    }
    state
}

/// Wait up to `grace` for the entry's child to exit, then SIGKILL it and
/// wait a little more. Whether it is gone.
async fn wait_ended(entry: &Shared, grace: Duration) -> bool {
    let ended = async |for_: Duration| {
        let end = tokio::time::Instant::now() + for_;
        while guard(entry).status.running() {
            if tokio::time::Instant::now() >= end {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    };
    if ended(grace).await {
        return true;
    }
    send_signal(entry, SIGKILL).await;
    ended(Duration::from_secs(2)).await
}

/// While this is held no preview starts.
pub struct Stopped(#[allow(dead_code)] tokio::sync::MutexGuard<'static, ()>);

/// Stop the preview of a customization that is about to be deleted, and
/// everything it started (GF445). `None` when it doesn't stop, or when a
/// preview is being started right now.
pub async fn stop_for_delete(store: &Store, customization_id: &str) -> Option<Stopped> {
    let ops = tokio::time::timeout(SHUTDOWN_GRACE, OPS.lock())
        .await
        .ok()?;
    let entry = guard(&ENTRIES).get(customization_id).cloned();
    if let Some(entry) = entry
        && guard(&entry).status.running()
    {
        send_signal(&entry, SIGTERM).await;
        if !wait_ended(&entry, SHUTDOWN_GRACE).await {
            return None;
        }
    }
    end_leftovers(store.root(), Some(customization_id)).await;
    Some(Stopped(ops))
}

/// `restartPreview(id)`: stop a running preview and give it 600 ms, end
/// what previews left in the range, then start afresh.
pub async fn restart_preview(
    store: &Store,
    live: &str,
    customization_id: &str,
) -> anyhow::Result<Value> {
    let _ops = OPS.lock().await;
    let existing = guard(&ENTRIES).get(customization_id).cloned();
    if let Some(e) = &existing
        && guard(e).status.running()
    {
        stop_preview(customization_id).await;
        tokio::time::sleep(RESTART_GRACE).await;
        wait_ended(e, Duration::ZERO).await;
    }
    end_leftovers(store.root(), None).await;
    guard(&ENTRIES).remove(customization_id);
    start_locked(store, live, customization_id).await
}

/// No preview starts from here on: the process is exiting.
pub fn refuse_starts() {
    let _all = guard(&SPAWNED);
    REFUSED.store(true, Ordering::SeqCst);
}

/// SIGKILL to every preview still running. It needs no runtime and doesn't
/// wait.
pub fn kill_left() {
    for e in guard(&SPAWNED).iter() {
        let e = guard(e);
        if let Some(pid) = e.pid.filter(|_| e.status.running()) {
            kill_pid(f64::from(pid), SIGKILL);
        }
    }
}

/// At server shutdown (TS: the `exit` / `SIGINT` / `SIGTERM` hooks): SIGTERM
/// every child still running, tracked or replaced, then SIGKILL the ones
/// alive 3 s later.
pub async fn shutdown() {
    let live = || -> Vec<Shared> {
        guard(&SPAWNED)
            .iter()
            .filter(|e| guard(e).status.running())
            .cloned()
            .collect()
    };
    let running = live();
    if running.is_empty() {
        return;
    }
    for e in &running {
        send_signal(e, SIGTERM).await;
    }
    let deadline = tokio::time::Instant::now() + SHUTDOWN_GRACE;
    while !live().is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let left = live();
    for e in &left {
        send_signal(e, SIGKILL).await;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while !live().is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claudius_agent::js;

    /// GF425: this server's own port and its Next's are never offered, free
    /// or not.
    #[tokio::test]
    async fn the_two_reserved_ports_are_never_offered() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        drop(held);
        assert_eq!(pick_free_port_of(port, port).await.unwrap(), port);
        for reserve in [reserve_port, reserve_ui_port] {
            reserve(port);
            assert!(pick_free_port_of(port, port).await.is_err());
            reserve(0);
        }
    }

    /// `bun install`'s run: a script without a shebang runs through
    /// `/bin/sh`, as Node's `spawnSync` runs it off Apple
    /// (`git::spawn_like_libuv`; TODO I44e). On Apple `posix_spawnp` falls
    /// back itself, so this can only fail on Linux.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_script_without_a_shebang_runs_through_sh() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("no-shebang");
        std::fs::write(&script, "printf '%s|' \"$0\" \"$@\"\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = script.to_str().unwrap();
        let run = spawn_sync(
            script,
            &["install"],
            dir.path().to_str().unwrap(),
            Vec::new(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(run.status, Some(0));
        assert_eq!(
            String::from_utf8(run.stdout).unwrap(),
            format!("{script}|install|")
        );
    }

    fn entry() -> Entry {
        Entry {
            customization_id: "c".into(),
            port: 3100,
            pid: Some(7),
            status: Status::Starting,
            started_at: 5,
            logs: Vec::new(),
            exit_code: None,
            exit_signal: None,
            error_message: None,
            signals: None,
        }
    }

    /// GF1115: the child is already gone when its watcher first runs, so the
    /// exit can be seen before its last lines.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_last_lines_come_before_the_exit() {
        let run = |script: &str| {
            let mut cmd = tokio::process::Command::new("sh");
            cmd.args(["-c", script])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let child = cmd.spawn().unwrap();
            std::thread::sleep(Duration::from_millis(300));
            child
        };
        let shared: Shared = Arc::new(Mutex::new(entry()));
        let (_tx, rx) = mpsc::unbounded_channel();
        watch(run("echo out; echo err >&2; exit 3"), shared.clone(), rx).await;
        let e = guard(&shared).snapshot();
        assert_eq!(e["logs"], json!(["out", "err", "[exit] code=3 signal=-"]));
        assert_eq!(e["exitCode"], 3);

        // A process left behind with the pipes open doesn't hold the exit up.
        let shared: Shared = Arc::new(Mutex::new(entry()));
        let (_tx, rx) = mpsc::unbounded_channel();
        let watcher = tokio::spawn(watch(run("echo out; sleep 3 & exit 0"), shared.clone(), rx));
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        let e = guard(&shared).snapshot();
        assert_eq!(e["logs"], json!(["out", "[exit] code=0 signal=-"]));
        assert_eq!(e["status"], "exited");
        watcher.abort();
    }

    #[test]
    fn readiness_is_the_ts_regex() {
        for yes in [
            "ready",
            "Ready in 5ms",
            "- READY -",
            "ready-made",
            "x ready",
            "started server on 0.0.0.0",
            "STARTED SERVER",
            "Listening on :3000",
            "\u{e9}ready\u{e9}",
            "(listening)",
        ] {
            assert!(is_ready_line(yes), "{yes}");
        }
        for no in [
            "",
            "Already",
            "readyz",
            "x_ready",
            "ready_",
            "ready1",
            "unready",
            "started  server",
            "started_server",
            "startedserver",
            "listen",
            "listenings",
            "re ady",
            "\u{17f}tarted server",
            "rea\u{2d9}dy",
        ] {
            assert!(!is_ready_line(no), "{no}");
        }
    }

    #[test]
    fn logs_split_per_chunk_flip_ready_and_keep_the_last_200() {
        let mut e = entry();
        e.push_log("a\r\nb\n\n\rc\r\r\n");
        assert_eq!(e.logs, ["a", "b", "\rc\r"]);
        assert_eq!(e.status, Status::Starting);
        e.push_log("x\nnow ready\ny");
        assert_eq!(e.status, Status::Ready);
        for i in 0..300 {
            e.push_log(&format!("{i}\n"));
        }
        assert_eq!(e.logs.len(), 200);
        assert_eq!(e.logs[0], "100");
        // Only `starting` turns `ready`.
        let mut e = entry();
        e.status = Status::Error;
        e.push_log("ready");
        assert_eq!(e.status, Status::Error);
    }

    #[test]
    fn only_a_next_is_a_next() {
        for yes in [
            "next-server (v16.0.0)",
            "node /h/c1/src/node_modules/.bin/next dev -p 3100",
            "/h/c1/src/node_modules/.bin/next dev",
        ] {
            assert!(runs_next(yes), "{yes}");
        }
        for no in [
            "claudius --next http://127.0.0.1:3000",
            "node server.js next",
            "",
        ] {
            assert!(!runs_next(no), "{no}");
        }
    }

    #[test]
    fn snapshots_keep_the_ts_key_order() {
        let mut e = entry();
        assert_eq!(
            js::stringify(&e.snapshot()),
            r#"{"customizationId":"c","status":"starting","port":3100,"pid":7,"startedAt":5,"exitCode":null,"exitSignal":null,"logs":[]}"#
        );
        e.error_message = Some(String::new());
        e.exit_signal = Some("SIGTERM");
        assert_eq!(
            js::stringify(&e.snapshot()),
            r#"{"customizationId":"c","status":"starting","port":3100,"pid":7,"startedAt":5,"exitCode":null,"exitSignal":"SIGTERM","errorMessage":"","logs":[]}"#
        );
        assert_eq!(
            js::stringify(&blank("x")),
            r#"{"customizationId":"x","status":"exited","port":null,"pid":null,"startedAt":null,"exitCode":null,"exitSignal":null,"logs":[]}"#
        );
    }

    #[test]
    fn the_node_dir_order_is_the_ts_order() {
        let has = |set: &'static [&'static str]| move |p: &str| set.contains(&p);
        let none: &[&str] = &[];
        let d = |s: &str| Some(s.to_owned());
        assert_eq!(
            resolve_node_dir_in(Some("/x/Node22"), None, has(none)),
            d("/x")
        );
        assert_eq!(
            resolve_node_dir_in(Some("/x/NODE.exe"), Some("/b"), has(&["/b/node"])),
            d("/x")
        );
        assert_eq!(
            resolve_node_dir_in(Some("/x/nodejs/bin/claudius"), None, has(none)),
            None
        );
        assert_eq!(
            resolve_node_dir_in(
                Some("/x/claudius"),
                Some(":/a:/b//c/:/d"),
                has(&["/b/c/node", "/d/node"])
            ),
            d("/b//c/")
        );
        assert_eq!(
            resolve_node_dir_in(
                None,
                Some("/a"),
                has(&["/usr/local/bin/node", "/usr/bin/node"])
            ),
            d("/usr/local/bin")
        );
        assert_eq!(
            resolve_node_dir_in(None, None, has(&["/opt/homebrew/bin/node"])),
            d("/opt/homebrew/bin")
        );
        assert_eq!(resolve_node_dir_in(None, Some(""), has(&["node"])), None);
    }

    #[test]
    fn bun_comes_from_home_then_path() {
        let has = |set: &'static [&'static str]| move |p: &str| set.contains(&p);
        let d = |s: &str| Some(s.to_owned());
        assert_eq!(
            resolve_bun_in(Some("/h"), Some("/p"), has(&["/h/.bun/bin/bun", "/p/bun"])),
            d("/h/.bun/bin/bun")
        );
        assert_eq!(
            resolve_bun_in(Some(""), Some("/p"), has(&[".bun/bin/bun", "/p/bun"])),
            d("/p/bun")
        );
        assert_eq!(
            resolve_bun_in(None, Some("::/q/./r/:/p"), has(&["/q/r/bun"])),
            d("/q/r/bun")
        );
        assert_eq!(resolve_bun_in(None, None, has(&["bun"])), None);
    }

    #[test]
    fn port_ranges_parse_or_fall_back() {
        assert_eq!(parse_range("20000-20005"), Some((20000, 20005)));
        assert_eq!(parse_range(" 7 - 7 "), Some((7, 7)));
        for bad in ["", "1", "0-5", "6-5", "a-b", "1-70000", "1-2-3"] {
            assert_eq!(parse_range(bad), None, "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn process_kill_takes_only_int32_pids() {
        let me = f64::from(std::process::id());
        assert!(kill_pid(me, 0));
        assert!(!kill_pid(me + 0.5, 0));
        assert!(!kill_pid(2_147_483_648.0, 0));
        assert!(!kill_pid(4_294_967_296.0 + me, 0));
        assert!(!kill_pid(2_147_483_647.0, 0));
    }

    #[test]
    fn build_preview_env_scrubs_and_pins_expected_vars() {
        let input = [
            ("__NEXT_PRIVATE_STANDALONE_CONFIG", "{}"),
            ("TURBOPACK", "1"),
            ("CLAUDIUS_PACKAGED", "1"),
            ("CLAUDIUS_ELECTRON", "1"),
            ("NEXT_DEPLOYMENT_ID", "dep"),
            ("CLAUDIUS_ACCESS_TOKEN", "secret-token"),
            ("CLAUDIUS_CHAT_ADMIN_TOKEN", "a-stand-in"),
            ("CLAUDIUS_OTHER", "kept"),
            ("NODE_ENV", "production"),
            ("PORT", "9999"),
            ("NEXT_TELEMETRY_DISABLED", "0"),
            ("CLAUDIUS_SCHEDULER_DISABLED", "0"),
            ("PATH", "/usr/bin"),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let got: HashMap<String, String> =
            build_preview_env_from(input, 3105, Some("/opt/node".into()))
                .into_iter()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.to_string_lossy().into_owned(),
                    )
                })
                .collect();
        for dropped in [
            "__NEXT_PRIVATE_STANDALONE_CONFIG",
            "TURBOPACK",
            "CLAUDIUS_PACKAGED",
            "CLAUDIUS_ELECTRON",
            "NEXT_DEPLOYMENT_ID",
            "CLAUDIUS_ACCESS_TOKEN",
            "CLAUDIUS_CHAT_ADMIN_TOKEN",
        ] {
            assert!(!got.contains_key(dropped), "{dropped} should be dropped");
        }
        assert_eq!(got.get("CLAUDIUS_OTHER").map(String::as_str), Some("kept"));
        assert_eq!(got.get("NODE_ENV").map(String::as_str), Some("development"));
        assert_eq!(
            got.get("NEXT_TELEMETRY_DISABLED").map(String::as_str),
            Some("1")
        );
        assert_eq!(got.get("PORT").map(String::as_str), Some("3105"));
        assert_eq!(
            got.get("CLAUDIUS_SCHEDULER_DISABLED").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            got.get("PATH").map(String::as_str),
            Some("/opt/node:/usr/bin")
        );
    }
}
