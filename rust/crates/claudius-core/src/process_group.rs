//! `lib/server/process-group.ts`: stop a process group, then force-kill
//! whatever is still alive after a grace period (CC 2.1.300, "force-kill
//! background commands still running 1.5 seconds after being asked to
//! stop").
//!
//! `pid` must lead its own process group (the child was spawned with Node's
//! `detached: true`, i.e. `setsid()` here), because both signals go to
//! `-pid`: that reaches the shell AND every descendant left in the group,
//! including `&` jobs (a non-interactive bash has job control off, so they
//! stay in the group).
//!
//! SIGTERM first, so well-behaved children can flush a last message;
//! SIGKILL after the grace, so a job that traps or ignores TERM
//! (`( trap '' TERM; sleep 999 ) &`) can't outlive the session. A SIGTERM
//! that finds no group at all (ESRCH) schedules no SIGKILL, as in TS: the
//! pgid could in theory be recycled before the timer fires.
//!
//! Scope, as in TS: session close ([`crate::bash_mode`]) and per-command
//! timeouts ([`crate::bash_mode`], [`crate::shell`]). The escalation runs on
//! a detached task, which the runtime drops when it shuts down — the same
//! reach as TS's `unref()`'d timer, which process exit drops.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// `KILL_GRACE_MS`.
pub const KILL_GRACE: Duration = Duration::from_millis(1500);

/// The groups this process started, for its exit.
struct Groups {
    /// Their leader runs.
    running: BTreeSet<u32>,
    /// Asked to stop, the SIGKILL still to come.
    stopping: BTreeSet<u32>,
}

static GROUPS: Mutex<Groups> = Mutex::new(Groups {
    running: BTreeSet::new(),
    stopping: BTreeSet::new(),
});

fn groups() -> MutexGuard<'static, Groups> {
    GROUPS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Programs a request waits for (git with its hooks, `gh`, a build), as the
/// targets `kill(2)` takes: a group's is negative.
static WORKING: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());
static WORK_OVER: AtomicBool = AtomicBool::new(false);

fn working() -> MutexGuard<'static, BTreeSet<i32>> {
    WORKING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One of [`WORKING`], until it is dropped.
pub(crate) struct Working(i32);

impl Drop for Working {
    fn drop(&mut self) {
        working().remove(&self.0);
    }
}

/// `pid` runs for a request; with `leads` its whole group does.
pub(crate) fn working_on(pid: u32, leads: bool) -> Working {
    let target = if leads { -(pid as i32) } else { pid as i32 };
    working().insert(target);
    Working(target)
}

/// Whether [`end_work`] was called: nothing in steps starts any more.
pub(crate) fn work_is_over() -> bool {
    WORK_OVER.load(Ordering::SeqCst)
}

/// The app quits and has waited long enough (GF725): what still runs for a
/// request gets SIGINT, as from Ctrl-C, on which git takes its locks away and
/// hook runners put back what they had set aside. What is left `grace` later
/// gets SIGKILL. Blocks until they are gone, and returns how many there were.
pub fn end_work(grace: Duration) -> usize {
    WORK_OVER.store(true, Ordering::SeqCst);
    #[cfg(unix)]
    {
        let end = Instant::now() + grace;
        let mut asked = BTreeSet::new();
        let mut left = BTreeSet::new();
        loop {
            // One that was just being started shows up a moment later.
            let mut new: Vec<i32> = working().difference(&asked).copied().collect();
            asked.extend(&new);
            new.extend(below(&new));
            for target in new {
                signal(target, libc::SIGINT);
                left.insert(target);
            }
            left.retain(|target| signal(*target, 0));
            if left.is_empty() && working().is_empty() {
                break;
            }
            if Instant::now() >= end {
                for target in &left {
                    signal(*target, libc::SIGKILL);
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        asked.len()
    }
    #[cfg(not(unix))]
    {
        let _ = (grace, Instant::now());
        0
    }
}

/// What the programs in `targets` that lead no group have started (a push's
/// hook or ssh), all the way down.
#[cfg(unix)]
fn below(targets: &[i32]) -> Vec<i32> {
    let mut found: Vec<i32> = targets.iter().copied().filter(|t| *t > 0).collect();
    let roots = found.len();
    if roots == 0 {
        return found;
    }
    let listed = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid="])
        .stdin(std::process::Stdio::null())
        .output();
    let text = listed.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let pairs: Vec<(i32, i32)> = text
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().map(str::parse);
            Some((words.next()?.ok()?, words.next()?.ok()?))
        })
        .collect();
    let mut at = 0;
    while let Some(parent) = found.get(at).copied() {
        at += 1;
        let children = pairs.iter().filter(|(_, p)| *p == parent).map(|(c, _)| *c);
        let children: Vec<i32> = children.filter(|c| !found.contains(c)).collect();
        found.extend(children);
    }
    found.split_off(roots)
}

/// A leader that must not outlive this process.
pub fn started(pid: u32) {
    groups().running.insert(pid);
}

/// It has exited.
pub fn ended(pid: u32) {
    groups().running.remove(&pid);
}

/// At the exit: until every group that was asked to stop has gone, or had
/// its SIGKILL.
pub async fn finish() {
    while !groups().stopping.is_empty() {
        #[cfg(unix)]
        groups().stopping.retain(|pid| signal_group(*pid, 0));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// SIGKILL to every group left. It needs no runtime and doesn't wait.
pub fn kill_left() {
    #[cfg(unix)]
    {
        let left = groups();
        for pid in left.running.union(&left.stopping) {
            signal_group(*pid, libc::SIGKILL);
        }
    }
}

/// `killProcessGroup(pid)`: SIGTERM the group `pid` leads, then SIGKILL the
/// survivors [`KILL_GRACE`] later.
pub fn kill_process_group(pid: u32) {
    kill_process_group_after(pid, KILL_GRACE);
}

/// `killProcessGroup(pid, graceMs)`.
pub fn kill_process_group_after(pid: u32, grace: Duration) {
    #[cfg(unix)]
    {
        // ESRCH: no member of the group is alive. Don't schedule a SIGKILL.
        if !signal_group(pid, libc::SIGTERM) {
            return;
        }
        groups().stopping.insert(pid);
        let kill = move || {
            signal_group(pid, libc::SIGKILL);
            groups().stopping.remove(&pid);
        };
        // TS: `setTimeout(…, graceMs).unref()`.
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    tokio::time::sleep(grace).await;
                    kill();
                });
            }
            // Off a runtime (a `Drop` on a plain thread): a detached thread
            // keeps the process alive no longer than the timer would.
            Err(_) => {
                let _ = std::thread::Builder::new()
                    .name("kill-group".into())
                    .spawn(move || {
                        std::thread::sleep(grace);
                        kill();
                    });
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (pid, grace);
}

/// `process.kill(-pid, sig)`; false when it failed (the group is gone).
#[cfg(unix)]
fn signal_group(pid: u32, sig: libc::c_int) -> bool {
    signal(-(pid as libc::pid_t), sig)
}

#[cfg(unix)]
fn signal(target: libc::pid_t, sig: libc::c_int) -> bool {
    // SAFETY: plain `kill(2)` on our child or the group it leads; one that
    // is already gone is just ESRCH.
    unsafe { libc::kill(target, sig) == 0 }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A group nobody is in is just ESRCH, and no SIGKILL is scheduled.
    #[tokio::test]
    async fn a_group_that_is_gone_is_ignored() {
        // pid 1 leads no group we may signal; an unused high pid is ESRCH.
        kill_process_group(0x3FFF_FFFF);
        kill_process_group_after(0x3FFF_FFFE, Duration::from_millis(1));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    /// The grace is TS's 1.5 s.
    #[test]
    fn the_grace_matches_the_ts_constant() {
        assert_eq!(KILL_GRACE, Duration::from_millis(1500));
    }

    /// A group that ignores SIGTERM dies at the SIGKILL, which is the whole
    /// point of the escalation (CC 2.1.300).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_group_that_ignores_sigterm_is_force_killed() {
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "trap '' TERM; while :; do sleep 1; done"]);
        // SAFETY: setsid is async-signal-safe and touches no Rust state.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut cmd, || {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = cmd.spawn().expect("sh");
        let pid = child.id();
        // Give the shell time to install the trap, then show that it ignores
        // a plain SIGTERM (its `sleep` children inherit the ignore).
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(signal_group(pid, libc::SIGTERM));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(child.try_wait().expect("wait").is_none(), "TERM killed it");
        kill_process_group_after(pid, Duration::from_millis(100));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().expect("wait") {
                #[cfg(unix)]
                assert_eq!(
                    std::os::unix::process::ExitStatusExt::signal(&status),
                    Some(libc::SIGKILL),
                    "{status:?}"
                );
                break;
            }
            assert!(std::time::Instant::now() < deadline, "survived the SIGKILL");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}
