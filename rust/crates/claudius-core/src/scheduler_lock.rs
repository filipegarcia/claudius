//! `lib/server/scheduler-lock.ts` (U14c1): one scheduler per `jobs.json`.
//!
//! Every Claudius process that runs scheduled jobs (the desktop app's Next,
//! the Rust server, the native app's engine) shares
//! `~/.claude/claudius/schedule`. Two of them arming the same jobs would
//! each fire every slot (the slot claim, `claim_slot`, keeps the second
//! from running it, but both still race for it). So the scheduler first
//! takes `scheduler.lock` next to `jobs.json`: the process that holds it
//! runs the jobs, the others leave them alone and try again later.
//!
//! The lock is a file holding its holder as JSON, `{"pid", "startedAt",
//! "host"}` (the process's pid, when the process started in ms since the
//! epoch, and `os.hostname()`), written in full to a temp file first and
//! then hard-linked into place, so it appears whole or not at all and only
//! one `link` can win.
//!
//! - **Held by a live process**: ours when it has our pid, else theirs. A
//!   holder is alive while its pid is (`kill(pid, 0)`, EPERM counting as
//!   alive) *and* that pid started when the lock says, within
//!   [`START_SLACK_MS`]: a pid reused after the holder died (a reboot, the
//!   pid space wrapping; this process too) is not the holder. A start time
//!   this process can't read counts as a match.
//! - **Held by a dead process, or unreadable**: stale, taken over. The
//!   takeover is serialized by creating `scheduler.lock.takeover` (a
//!   directory: `mkdir` is exclusive): its owner unlinks the lock only if
//!   it still holds what was judged stale, then everyone races `link`
//!   again. A takeover directory older than [`TAKEOVER_STALE_MS`] was left
//!   by a process that died in it, and is removed.
//!
//! The host is recorded for whoever reads the file; liveness is judged on
//! this machine regardless (macOS renames the host as networks change, and
//! a lock that could never be taken over would stop every job).
//!
//! An I/O error other than "it exists" (a file system without hard links,
//! a read-only home) can't be resolved, so the scheduler runs as it did
//! before the lock, unlocked ([`Acquire::Unlocked`]); the slot claim still
//! keeps a slot to one run.
//!
//! The holder releases the lock on exit (`release`): the server and the
//! native app from their shutdown, Next from `process.on("exit")`. A
//! process that dies leaves it behind, and the next one takes it over.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::js_num;
use crate::scheduler::pid_alive;

/// The lock's file name, next to `jobs.json`.
pub const LOCK_FILE: &str = "scheduler.lock";
/// The directory a takeover holds while it replaces a stale lock.
pub const TAKEOVER_DIR: &str = "scheduler.lock.takeover";
/// A takeover directory older than this is left over from a dead process.
pub const TAKEOVER_STALE_MS: f64 = 10_000.0;
/// How far a live pid's start time may be from the lock's `startedAt` and
/// still be its holder (`ps` reads it to the second; Node's own is its
/// uptime's).
pub const START_SLACK_MS: f64 = 2_000.0;

/// A lock's holder: `{pid, startedAt, host}`.
#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    pub pid: f64,
    pub started_at: f64,
    pub host: String,
}

impl Holder {
    /// This process.
    pub fn this_process() -> Holder {
        let pid = std::process::id();
        let started_at = i32::try_from(pid)
            .ok()
            .and_then(process_start_ms)
            .unwrap_or_else(crate::scheduler::process_started_ms);
        Holder {
            pid: f64::from(pid),
            started_at: started_at.round(),
            host: crate::settings_export::hostname(),
        }
    }

    /// The file's text: `JSON.stringify({pid, startedAt, host}) + "\n"`.
    pub fn to_text(&self) -> String {
        let v = json!({
            "pid": js_num(self.pid),
            "startedAt": js_num(self.started_at),
            "host": self.host,
        });
        format!("{}\n", claudius_agent::js::stringify(&v))
    }

    /// A lock file's holder: `None` unless it is an object with a numeric
    /// `pid` and `startedAt` (`host` may be anything; a string is kept).
    pub fn parse(text: &str) -> Option<Holder> {
        let v: Value = serde_json::from_str(text.trim()).ok()?;
        let pid = v.get("pid")?.as_f64()?;
        let started_at = v.get("startedAt")?.as_f64()?;
        let host = v
            .get("host")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Some(Holder {
            pid,
            started_at,
            host,
        })
    }

    /// The same process: its pid and start time (the host is only a label).
    pub fn same_process(&self, other: &Holder) -> bool {
        self.pid == other.pid && self.started_at == other.started_at
    }
}

/// When `pid` started, in ms since the epoch: `None` where it can't be read
/// (no such process, another user's on some systems, another OS).
#[cfg(target_os = "macos")]
pub fn process_start_ms(pid: i32) -> Option<f64> {
    if pid <= 0 {
        return None;
    }
    // SAFETY: `info` is a zeroed `proc_bsdinfo` and its size is passed.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (n == size)
        .then_some(info.pbi_start_tvsec as f64 * 1000.0 + info.pbi_start_tvusec as f64 / 1000.0)
}

/// When `pid` started, in ms since the epoch: `/proc/<pid>/stat`'s
/// `starttime` (clock ticks after boot) past `/proc/stat`'s `btime`.
#[cfg(target_os = "linux")]
pub fn process_start_ms(pid: i32) -> Option<f64> {
    if pid <= 0 {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Fields after the `(comm)`, which may hold spaces: `state` is field 3,
    // `starttime` field 22.
    let ticks: f64 = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()?;
    let boot: f64 = std::fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    // SAFETY: `sysconf` only reads a constant.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    (hz > 0).then_some((boot + ticks / hz as f64) * 1000.0)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn process_start_ms(_pid: i32) -> Option<f64> {
    None
}

/// Whether the lock's holder still runs: its pid is alive and started when
/// the lock says (see the module docs).
pub fn holder_alive(h: &Holder) -> bool {
    if !pid_alive(h.pid) {
        return false;
    }
    match i32::try_from(h.pid as i64).ok().and_then(process_start_ms) {
        Some(at) => (at - h.started_at).abs() <= START_SLACK_MS,
        None => true,
    }
}

/// What a [`SchedulerLock::try_acquire`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acquire {
    /// This process holds the lock.
    Held,
    /// Another live process does.
    Elsewhere,
    /// The lock couldn't be read or written: run unlocked.
    Unlocked,
}

/// Where this process stands with the lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockState {
    /// Not asked yet.
    Unknown,
    Held,
    Elsewhere,
    Unlocked,
}

/// `scheduler.lock` under a store's root, for one holder (this process,
/// unless a test names another).
pub struct SchedulerLock {
    root: PathBuf,
    me: Holder,
    state: Mutex<LockState>,
}

fn now_ms() -> f64 {
    crate::now_ms() as f64
}

fn modified_ms(path: &Path) -> Option<f64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as f64)
}

/// `text`, whole, linked into place as `<root>/<file>`: `Ok(false)` when a
/// lock is already there. The updater's lock ([`crate::updater::lock`])
/// shares this and [`take_over`].
pub(crate) fn link_record(root: &Path, file: &str, pid: f64, text: &str) -> Result<bool, ()> {
    let tmp = root.join(format!("{file}.{}.{}.tmp", js_num(pid), crate::now_ms()));
    if std::fs::write(&tmp, text).is_err() {
        return Err(());
    }
    let r = std::fs::hard_link(&tmp, root.join(file));
    let _ = std::fs::remove_file(&tmp);
    match r {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => Err(()),
    }
}

/// Remove the stale lock `seen`, holding the takeover directory: `false`
/// when another process is taking it over.
pub(crate) fn take_over(root: &Path, file: &str, takeover_dir: &str, seen: &str) -> bool {
    let (path, dir) = (root.join(file), root.join(takeover_dir));
    if let Err(e) = std::fs::create_dir(&dir) {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return false;
        }
        // Left by a process that died taking over: clear it, and race
        // again next round.
        if modified_ms(&dir).is_some_and(|at| now_ms() - at > TAKEOVER_STALE_MS) {
            let _ = std::fs::remove_dir(&dir);
            return true;
        }
        return false;
    }
    // Only what was judged stale: a lock taken meanwhile stays.
    if std::fs::read_to_string(&path).is_ok_and(|now| now == seen) {
        let _ = std::fs::remove_file(&path);
    }
    let _ = std::fs::remove_dir(&dir);
    true
}

impl SchedulerLock {
    /// The lock of the store at `root`, held for this process.
    pub fn new(root: PathBuf) -> SchedulerLock {
        SchedulerLock::with_holder(root, Holder::this_process())
    }

    /// The lock held for `me` (tests: another "process").
    pub fn with_holder(root: PathBuf, me: Holder) -> SchedulerLock {
        SchedulerLock {
            root,
            me,
            state: Mutex::new(LockState::Unknown),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.root.join(LOCK_FILE)
    }

    pub fn holder(&self) -> &Holder {
        &self.me
    }

    pub fn state(&self) -> LockState {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self, s: LockState) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    /// Who holds the lock now, as its file says.
    pub fn read_holder(&self) -> Option<Holder> {
        Holder::parse(&std::fs::read_to_string(self.path()).ok()?)
    }

    /// Take the lock unless a live process holds it (see the module docs).
    pub fn try_acquire(&self) -> Acquire {
        let r = self.acquire();
        self.set(match r {
            Acquire::Held => LockState::Held,
            Acquire::Elsewhere => LockState::Elsewhere,
            Acquire::Unlocked => LockState::Unlocked,
        });
        r
    }

    fn acquire(&self) -> Acquire {
        if std::fs::create_dir_all(&self.root).is_err() {
            return Acquire::Unlocked;
        }
        let path = self.path();
        // Three rounds: a stale lock removed in one is raced for in the next.
        for _ in 0..3 {
            match link_record(&self.root, LOCK_FILE, self.me.pid, &self.me.to_text()) {
                Ok(true) => return Acquire::Held,
                Ok(false) => {}
                Err(()) => return Acquire::Unlocked,
            }
            let Ok(seen) = std::fs::read_to_string(&path) else {
                // Gone between the link and the read: race again.
                continue;
            };
            match Holder::parse(&seen) {
                // Alive with our pid: us. Our pid with another start time
                // was a dead holder's: stale, rewritten with ours.
                Some(h) if holder_alive(&h) => {
                    return if h.pid == self.me.pid {
                        Acquire::Held
                    } else {
                        Acquire::Elsewhere
                    };
                }
                // Dead, or not a lock we can read: stale.
                _ => {}
            }
            if !take_over(&self.root, LOCK_FILE, TAKEOVER_DIR, &seen) {
                return Acquire::Elsewhere;
            }
        }
        Acquire::Elsewhere
    }

    /// Give the lock up if this process holds it (its file names us).
    pub fn release(&self) {
        if self.state() == LockState::Held
            && self.read_holder().is_some_and(|h| h.same_process(&self.me))
        {
            let _ = std::fs::remove_file(self.path());
        }
        self.set(LockState::Unknown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Holder {
        Holder::this_process()
    }

    /// Another live process: this one's pid and start time under another
    /// host label is still this process, so a real child stands in.
    fn child() -> (std::process::Child, Holder) {
        let child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("sleep");
        let pid = child.id() as i32;
        let started_at = process_start_ms(pid).expect("the child's start time");
        (
            child,
            Holder {
                pid: f64::from(pid),
                started_at,
                host: "elsewhere".into(),
            },
        )
    }

    #[test]
    fn the_record_is_json_stringify_order_and_parses_back() {
        let h = Holder {
            pid: 42.0,
            started_at: 1_798_323_756_689.0,
            host: "mbp.local".into(),
        };
        assert_eq!(
            h.to_text(),
            "{\"pid\":42,\"startedAt\":1798323756689,\"host\":\"mbp.local\"}\n"
        );
        assert_eq!(Holder::parse(&h.to_text()), Some(h));
        for bad in [
            "",
            "{",
            "null",
            "[]",
            "{\"pid\":\"1\",\"startedAt\":1}",
            "{\"pid\":1}",
        ] {
            assert_eq!(Holder::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn this_process_is_alive_and_its_start_time_reads() {
        let h = me();
        assert_eq!(h.pid, f64::from(std::process::id()));
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let at = process_start_ms(std::process::id() as i32).unwrap();
            assert!((at - h.started_at).abs() < 1.0);
            assert!(at <= now_ms() && at > now_ms() - 3_600_000.0);
        }
        assert!(holder_alive(&h));
        // The same pid with another start time is a reused pid.
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let reused = Holder {
                started_at: h.started_at - 60_000.0,
                ..h.clone()
            };
            assert!(!holder_alive(&reused));
        }
        assert!(!holder_alive(&Holder {
            pid: f64::from(i32::MAX),
            ..h
        }));
    }

    #[test]
    fn the_first_takes_it_a_live_holder_keeps_it_and_release_frees_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("schedule");
        let a = SchedulerLock::new(root.clone());
        assert_eq!(a.state(), LockState::Unknown);
        assert_eq!(a.try_acquire(), Acquire::Held);
        assert_eq!(a.read_holder().as_ref(), Some(a.holder()));
        // Again: still ours.
        assert_eq!(a.try_acquire(), Acquire::Held);
        // No temp file left behind.
        let names: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![LOCK_FILE.to_owned()]);

        // A live other process holds it: not ours, and our release leaves it.
        let (mut kid, holder) = child();
        std::fs::write(a.path(), holder.to_text()).unwrap();
        let b = SchedulerLock::new(root.clone());
        assert_eq!(b.try_acquire(), Acquire::Elsewhere);
        assert_eq!(b.state(), LockState::Elsewhere);
        b.release();
        assert_eq!(b.read_holder(), Some(holder.clone()));

        // It dies: the lock is stale and taken over.
        kid.kill().unwrap();
        kid.wait().unwrap();
        assert_eq!(b.try_acquire(), Acquire::Held);
        assert_eq!(b.read_holder().as_ref(), Some(b.holder()));
        assert!(!root.join(TAKEOVER_DIR).exists());
        b.release();
        assert!(!b.path().exists());
        assert_eq!(b.state(), LockState::Unknown);
    }

    #[test]
    fn a_stale_or_unreadable_lock_is_taken_over_but_not_during_a_live_takeover() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let lock = SchedulerLock::new(root.clone());
        let dead = Holder {
            pid: f64::from(i32::MAX),
            started_at: 1.0,
            host: "gone".into(),
        };
        // A takeover in progress (fresh directory): wait for it.
        std::fs::write(lock.path(), dead.to_text()).unwrap();
        std::fs::create_dir(root.join(TAKEOVER_DIR)).unwrap();
        assert_eq!(lock.try_acquire(), Acquire::Elsewhere);
        assert_eq!(lock.read_holder(), Some(dead.clone()));
        // Its owner died long ago: cleared, and the stale lock taken over.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::open(root.join(TAKEOVER_DIR))
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert_eq!(lock.try_acquire(), Acquire::Held);
        assert!(!root.join(TAKEOVER_DIR).exists());
        lock.release();
        // Garbage in the file: stale too.
        std::fs::write(lock.path(), "{half").unwrap();
        assert_eq!(lock.try_acquire(), Acquire::Held);
        assert_eq!(lock.read_holder().as_ref(), Some(lock.holder()));
    }

    #[test]
    fn a_reused_pid_is_not_the_holder() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = SchedulerLock::new(tmp.path().to_path_buf());
        // Our own pid, but a process that started an hour earlier: the
        // holder died and its pid came back as us. Ours, rewritten with our
        // start time so no other process takes it for stale.
        let ghost = Holder {
            started_at: lock.holder().started_at - 3_600_000.0,
            ..lock.holder().clone()
        };
        std::fs::write(lock.path(), ghost.to_text()).unwrap();
        assert_eq!(lock.try_acquire(), Acquire::Held);
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            assert_eq!(lock.read_holder().as_ref(), Some(lock.holder()));
        }
    }

    #[test]
    fn a_store_that_cant_be_written_runs_unlocked() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("not-a-dir");
        std::fs::write(&file, "").unwrap();
        let lock = SchedulerLock::new(file.join("schedule"));
        assert_eq!(lock.try_acquire(), Acquire::Unlocked);
        assert_eq!(lock.state(), LockState::Unlocked);
    }
}
