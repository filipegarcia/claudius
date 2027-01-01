//! The programs an update runs (GF1063): each has a time limit, and `bun`,
//! the front door's build and Claude can be stopped. The TS waits for ever.
//!
//! Each one leads its own process group, and all of it is ended, so what
//! `bun` started goes too. A git command is never stopped by hand: ended
//! between the stash and the restore it would leave half a tree.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio_util::sync::CancellationToken;

use crate::exec_file::{ExecFileOptions, exec_file};
use crate::process_group;
use crate::scheduler_lock::process_start_ms;
use crate::updater::git::Stream;

/// What is read after the program is gone: one of its children may keep the
/// pipes.
const AFTER_EXIT: Duration = Duration::from_secs(2);

/// The stop of the update that runs.
static STOP: Mutex<Option<CancellationToken>> = Mutex::new(None);

/// A new update: a stop of the last one isn't for it.
pub(super) fn new_run() {
    *STOP.lock().unwrap_or_else(PoisonError::into_inner) = Some(CancellationToken::new());
}

pub(super) fn end_run() {
    STOP.lock().unwrap_or_else(PoisonError::into_inner).take();
}

pub(super) fn token() -> CancellationToken {
    let stop = STOP.lock().unwrap_or_else(PoisonError::into_inner);
    stop.clone().unwrap_or_default()
}

/// Stop the update this process runs. It ends at its next step that can be
/// stopped. `false`: none runs here.
pub fn stop() -> bool {
    let stop = STOP.lock().unwrap_or_else(PoisonError::into_inner);
    stop.as_ref().map(CancellationToken::cancel).is_some()
}

pub const STOPPED: &str = "stopped by you";

/// What `limit` gives: the time, or `$CLAUDIUS_UPDATER_LIMIT_MS` (tests).
pub(super) fn limit(of: Duration) -> Duration {
    let ms = std::env::var("CLAUDIUS_UPDATER_LIMIT_MS").ok();
    ms.and_then(|v| v.parse().ok())
        .map_or(of, Duration::from_millis)
}

pub(super) fn too_long(limit: Duration) -> String {
    match limit.as_secs() {
        s if s >= 120 => format!("ended after {} minutes", s / 60),
        s => format!("ended after {s} seconds"),
    }
}

/// How a program may end before its time.
#[derive(Clone, Copy)]
pub(super) struct Bounds {
    pub limit: Duration,
    /// Stopped with the update, and killed when Claudius exits.
    pub stoppable: bool,
}

/// Its own process group.
pub(super) fn own_group(command: &mut Command) {
    #[cfg(unix)]
    {
        claudius_agent::prepare_fork();
        // SAFETY: setsid, fcntl and close are async-signal-safe and touch no
        // Rust state.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                claudius_agent::close_leaked_fds()
            });
        }
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// Read `child` to its end: its exit code (`None` after a signal), or why it
/// was ended.
pub(super) async fn drive(
    child: &mut Child,
    bounds: Bounds,
    mut on_chunk: impl FnMut(&[u8], Stream),
) -> Result<Option<i32>, String> {
    let pid = child.id();
    if bounds.stoppable
        && let Some(pid) = pid
    {
        process_group::started(pid);
    }
    let stop = if bounds.stoppable {
        token()
    } else {
        CancellationToken::new()
    };
    let (mut stdout, mut stderr) = (child.stdout.take(), child.stderr.take());
    let (mut out_buf, mut err_buf) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    let (mut status, mut ended) = (None, None);
    let limit = tokio::time::sleep(bounds.limit);
    let late = tokio::time::sleep(Duration::MAX);
    tokio::pin!(limit, late);
    while stdout.is_some() || stderr.is_some() || status.is_none() {
        tokio::select! {
            r = read_some(&mut stdout, &mut out_buf), if stdout.is_some() => match r {
                Ok(n) if n > 0 => on_chunk(&out_buf[..n], Stream::Out),
                _ => stdout = None,
            },
            r = read_some(&mut stderr, &mut err_buf), if stderr.is_some() => match r {
                Ok(n) if n > 0 => on_chunk(&err_buf[..n], Stream::Err),
                _ => stderr = None,
            },
            s = child.wait(), if status.is_none() => {
                status = Some(s);
                late.as_mut().reset(tokio::time::Instant::now() + AFTER_EXIT);
            }
            () = &mut late, if status.is_some() => break,
            () = stop.cancelled(), if status.is_none() && ended.is_none() => {
                ended = Some(STOPPED.to_owned());
                end(pid);
            }
            () = &mut limit, if status.is_none() && ended.is_none() => {
                ended = Some(too_long(bounds.limit));
                end(pid);
            }
        }
    }
    if bounds.stoppable
        && let Some(pid) = pid
    {
        process_group::ended(pid);
    }
    match ended {
        Some(why) => Err(why),
        None => Ok(status.and_then(Result::ok).and_then(|s| s.code())),
    }
}

fn end(pid: Option<u32>) {
    if let Some(pid) = pid {
        process_group::kill_process_group(pid);
    }
}

/// What `pid` started and that still runs, with its start: Claude's tools run
/// in sessions of their own, so no group holds them.
pub(super) async fn descendants(pid: u32) -> Vec<(i32, f64)> {
    let opts = ExecFileOptions {
        cwd: None,
        timeout_ms: 10_000,
        max_buffer: 16 * 1024 * 1024,
    };
    let Ok(out) = exec_file("ps", &["-axo", "pid=,ppid="], opts).await else {
        return Vec::new();
    };
    let rows: Vec<(i32, i32)> = out
        .stdout
        .lines()
        .filter_map(|l| {
            let mut n = l.split_whitespace().map(str::parse);
            Some((n.next()?.ok()?, n.next()?.ok()?))
        })
        .collect();
    let mut found = vec![pid as i32];
    let mut at = 0;
    while let Some(&parent) = found.get(at) {
        let kids = rows.iter().filter(|(_, of)| *of == parent);
        let kids: Vec<i32> = kids.map(|(kid, _)| *kid).collect();
        found.extend(
            kids.iter()
                .filter(|k| !found.contains(k))
                .collect::<Vec<_>>(),
        );
        at += 1;
    }
    let started = |p: &i32| Some((*p, process_start_ms(*p)?));
    found[1..].iter().filter_map(started).collect()
}

/// End the ones of `descendants` that outlived it, and wait until they have
/// gone.
pub(super) async fn end_left(left: Vec<(i32, f64)>) {
    for _ in 0..40 {
        // Not another process that got the number since.
        let same = |(p, at): &&(i32, f64)| process_start_ms(*p) == Some(*at);
        let alive: Vec<i32> = left.iter().filter(same).map(|(p, _)| *p).collect();
        if alive.is_empty() {
            return;
        }
        #[cfg(unix)]
        for pid in alive {
            // SAFETY: plain kill(2) on a process that Claude started.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// One read from a pipe that is still open.
async fn read_some<R: tokio::io::AsyncRead + Unpin>(
    pipe: &mut Option<R>,
    buf: &mut [u8],
) -> std::io::Result<usize> {
    use tokio::io::AsyncReadExt;
    match pipe.as_mut() {
        Some(p) => p.read(buf).await,
        None => Ok(0),
    }
}
