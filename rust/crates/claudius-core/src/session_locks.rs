//! U23a: the per-session owner lock, port of `lib/server/session-locks.ts`.
//!
//! Every Claudius process on one HOME (the desktop app's TS server, this
//! server, the native app's in-process engine) takes
//! `~/.claude/.claudius/session-locks/<id>.json` before it spawns a session's
//! CLI, and drops it when the session closes or the process exits: two
//! `claude --resume` runs on one transcript both append to it (U23).
//!
//! The lock is `{pid, pidStartedAt, host, takenAt}`, written atomically
//! (temp file + rename), byte for byte as the TS writes it. It's stale, and
//! taken over silently, when its pid is dead or that pid's start time isn't
//! the one recorded (a reused pid). A live owner's lock refuses the resume
//! ([`SessionOwnedError`], the create route's 409) unless the request takes
//! over, which rewrites it; the old owner notices on its next check (before
//! each send and every [`CLAIM_CHECK_MS`]) and closes its CLI.
//!
//! The start time is `ps -o lstart= -p <pid>` under `TZ=UTC LC_ALL=C`, in
//! both stacks, so a lock one writes compares equal in the other.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};

use serde_json::{Value, json};

use crate::{atomic_write, node_path, paths};

/// The create route's 409 `error`, and [`SessionOwnedError`]'s message.
pub const SESSION_OWNED_ERROR: &str = "session owned by another process";

/// How often an owner re-reads its locks.
pub const CLAIM_CHECK_MS: u64 = 5_000;

/// Who a process is, as its locks record it.
#[derive(Clone, Debug, PartialEq)]
pub struct LockIdentity {
    pub pid: i64,
    /// Epoch ms the pid started, as `ps -o lstart=` reports it (`None`:
    /// unknown).
    pub pid_started_at: Option<f64>,
    pub host: String,
}

impl LockIdentity {
    /// `sameIdentity(a, b)`: the same process, by its pid and start time. The
    /// host only counts when the start time is unknown: macOS renames the
    /// host as networks change, and an owner that no longer knew its own lock
    /// would close its live sessions.
    pub fn same_process(&self, other: &LockIdentity) -> bool {
        self.pid == other.pid
            && self.pid_started_at == other.pid_started_at
            && (self.pid_started_at.is_some() || self.host == other.host)
    }
}

/// The CLI that a lock's owner runs for the session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cli {
    pub pid: i64,
    pub started_at: f64,
}

/// A lock file's `{pid, pidStartedAt, host, takenAt}`, and this server's
/// `{cliPid, cliPidStartedAt}`, which the TS doesn't write and skips.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionLock {
    pub who: LockIdentity,
    pub taken_at: f64,
    pub cli: Option<Cli>,
}

/// What the 409 and `claim_lost` say about an owner: `{pid, host, takenAt}`.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionOwner {
    pub pid: i64,
    pub host: String,
    pub taken_at: f64,
}

impl SessionOwner {
    pub fn to_json(&self) -> Value {
        json!({"pid": self.pid, "host": self.host, "takenAt": num(self.taken_at)})
    }
}

/// `SessionOwnedError`: another live process owns the session.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("session owned by another process")]
pub struct SessionOwnedError {
    pub owner: SessionOwner,
}

/// A JSON number as `JSON.stringify` prints it (an integral value without
/// the `.0`).
fn num(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

/// `~/.claude/.claudius/session-locks`.
pub fn session_locks_dir() -> String {
    let root = paths::claudius_root().display().to_string();
    node_path::resolve(&[&root, "session-locks"])
}

/// `/^[\w-]+$/`.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Days from 1970-01-01 to the first of `month` (1–12) in `year`.
fn days_from_civil(year: i64, month: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `parseLstart(text)`: `ps -o lstart=` as printed under `TZ=UTC LC_ALL=C`
/// ("Sat Dec 26 22:55:01 2026") in epoch ms (`Date.UTC`), or `None` when it
/// isn't that shape.
pub fn parse_lstart(text: &str) -> Option<f64> {
    let parts: Vec<&str> = claudius_agent::js::trim(text).split_whitespace().collect();
    let [_, mon, day, time, year] = parts.as_slice() else {
        return None;
    };
    let month = MONTHS.iter().position(|m| m == mon)? as i64;
    let hms: Vec<&str> = time.split(':').collect();
    if hms.len() != 3 {
        return None;
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if ![*day, *year, hms[0], hms[1], hms[2]]
        .into_iter()
        .all(digits)
    {
        return None;
    }
    let n = |s: &str| s.parse::<i64>().ok();
    let (mut year, day) = (n(year)?, n(day)?);
    let (h, m, s) = (n(hms[0])?, n(hms[1])?, n(hms[2])?);
    // `Date.UTC` reads a year 0–99 as 1900–1999.
    if (0..=99).contains(&year) {
        year += 1900;
    }
    if year > 275_760 {
        return None;
    }
    let days = days_from_civil(year, month + 1) + day - 1;
    let ms = days * 86_400_000 + h * 3_600_000 + m * 60_000 + s * 1000;
    (ms.abs() <= 8_640_000_000_000_000).then_some(ms as f64)
}

/// `pidStartTime(pid)`: when `pid` started (epoch ms, 1 s resolution), or
/// `None` when `ps` can't say (no such pid, no `ps`).
pub fn pid_start_time(pid: i64) -> Option<f64> {
    if cfg!(windows) || pid <= 0 || pid > 9_007_199_254_740_991 {
        return None;
    }
    let out = std::process::Command::new("ps")
        .arg("-o")
        .arg("lstart=")
        .arg("-p")
        .arg(pid.to_string())
        .env("TZ", "UTC")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_lstart(&String::from_utf8_lossy(&out.stdout))
}

/// `selfIdentity()`: this process, its start time read once.
pub fn self_identity() -> LockIdentity {
    static START: OnceLock<Option<f64>> = OnceLock::new();
    let pid = i64::from(std::process::id());
    LockIdentity {
        pid,
        pid_started_at: *START.get_or_init(|| pid_start_time(pid)),
        host: crate::settings_export::hostname(),
    }
}

/// `ownerOf(lock)`.
pub fn owner_of(lock: &SessionLock) -> SessionOwner {
    SessionOwner {
        pid: lock.who.pid,
        host: lock.who.host.clone(),
        taken_at: lock.taken_at,
    }
}

/// `isStaleLock(lock)`: its pid is dead, or now belongs to a process that
/// started at another time. Another host's lock can't be probed, so it never
/// reads stale.
pub fn is_stale_lock(lock: &SessionLock) -> bool {
    if lock.who.host != crate::settings_export::hostname() {
        return false;
    }
    if !crate::scheduler::pid_alive(lock.who.pid as f64) {
        return true;
    }
    let Some(recorded) = lock.who.pid_started_at else {
        return false;
    };
    pid_start_time(lock.who.pid).is_some_and(|started| started != recorded)
}

fn parse_lock(text: &str) -> Option<SessionLock> {
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    let pid = o.get("pid")?.as_f64()?;
    if pid.fract() != 0.0 || pid <= 0.0 || pid > 9_007_199_254_740_991.0 {
        return None;
    }
    let pid_started_at = match o.get("pidStartedAt")? {
        Value::Null => None,
        Value::Number(n) => Some(n.as_f64()?),
        _ => return None,
    };
    let host = o.get("host")?.as_str()?.to_owned();
    let taken_at = o.get("takenAt")?.as_f64()?;
    let cli = || {
        Some(Cli {
            pid: o.get("cliPid")?.as_i64().filter(|p| *p > 1)?,
            started_at: o.get("cliPidStartedAt")?.as_f64()?,
        })
    };
    Some(SessionLock {
        who: LockIdentity {
            pid: pid as i64,
            pid_started_at,
            host,
        },
        taken_at,
        cli: cli(),
    })
}

/// `<id>`'s lock, or `None` when there's none (or it isn't one).
pub fn read_session_lock(id: &str) -> Option<SessionLock> {
    if !valid_id(id) {
        return None;
    }
    let base = session_locks_dir();
    let file = node_path::resolve(&[&base, &format!("{id}.json")]);
    if !file.starts_with(&format!("{base}/")) {
        return None;
    }
    parse_lock(&std::fs::read_to_string(&file).ok()?)
}

/// The lock file's text: `JSON.stringify(lock, null, 2)` and a newline.
pub fn lock_text(lock: &SessionLock) -> String {
    let mut v = json!({
        "pid": lock.who.pid,
        "pidStartedAt": lock.who.pid_started_at.map_or(Value::Null, num),
        "host": lock.who.host,
        "takenAt": num(lock.taken_at),
    });
    if let Some(cli) = lock.cli {
        v["cliPid"] = json!(cli.pid);
        v["cliPidStartedAt"] = num(cli.started_at);
    }
    format!("{}\n", serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// Write `<id>`'s lock: a temp file renamed over it. Best effort.
fn write_session_lock(id: &str, lock: &SessionLock) -> bool {
    write_session_lock_if(id, lock, || true)
}

/// [`write_session_lock`], if `still` says so right before the new lock takes
/// the old one's place.
fn write_session_lock_if(id: &str, lock: &SessionLock, still: impl FnOnce() -> bool) -> bool {
    if !valid_id(id) {
        return false;
    }
    let base = session_locks_dir();
    let file = node_path::resolve(&[&base, &format!("{id}.json")]);
    if !file.starts_with(&format!("{base}/")) {
        return false;
    }
    std::fs::create_dir_all(&base).is_ok()
        && matches!(
            atomic_write::replace_if(&file, &lock_text(lock), still),
            Ok(true)
        )
}

/// `Date.now()`, strictly increasing within the process.
fn next_taken_at() -> f64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = crate::now_ms();
    let mut prev = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(prev + 1);
        match LAST.compare_exchange(prev, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next as f64,
            Err(p) => prev = p,
        }
    }
}

/// Locks this process wrote and still holds, for [`release_all`].
fn held() -> MutexGuard<'static, HashMap<String, LockIdentity>> {
    static HELD: LazyLock<Mutex<HashMap<String, LockIdentity>>> = LazyLock::new(Default::default);
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `acquireSessionLock(id, { takeover, self })`: take `<id>`'s lock for
/// `me` when it's free, stale or already `me`'s, or held by a live owner and
/// `takeover` is set; otherwise `Err` with the owner. A lock that can't be
/// written doesn't stop the session (the check re-takes it later).
pub fn acquire_session_lock(
    id: &str,
    takeover: bool,
    me: &LockIdentity,
) -> Result<SessionLock, SessionOwnedError> {
    if let Some(current) = read_session_lock(id)
        && !takeover
        && !current.who.same_process(me)
        && !is_stale_lock(&current)
    {
        return Err(SessionOwnedError {
            owner: owner_of(&current),
        });
    }
    let lock = SessionLock {
        who: me.clone(),
        taken_at: next_taken_at(),
        cli: None,
    };
    if write_session_lock(id, &lock) {
        held().insert(id.to_owned(), me.clone());
    }
    Ok(lock)
}

/// Notes in the lock that `me` holds on `<id>` which CLI runs the session,
/// for [`end_left_cli`]. Blocking.
pub fn note_cli(id: &str, me: &LockIdentity, pid: u32) {
    let pid = i64::from(pid);
    let Some(started_at) = pid_start_time(pid) else {
        return;
    };
    // Not after its release, which takes it out of here before the file.
    let held = held();
    let mine = || read_session_lock(id).filter(|l| l.who.same_process(me));
    if held.get(id).is_some_and(|who| who.same_process(me))
        && let Some(lock) = mine()
    {
        let cli = Some(Cli { pid, started_at });
        // Not over the lock of a process that took the chat over meanwhile.
        write_session_lock_if(id, &SessionLock { cli, ..lock }, || mine().is_some());
    }
}

/// How long a CLI has to exit after SIGTERM.
const LEFT_CLI_MS: u64 = 5_000;

/// Ends the CLI that a Claudius left on `<id>` when it crashed: it can go on
/// with its turn, and a second one on the transcript would both write to it.
/// Only one that is proven to be that CLI, by its pid and start time, and
/// only when the Claudius that ran it is gone. The TS starts the second one.
/// Returns once it's gone, or after a few seconds. Blocking.
pub fn end_left_cli(id: &str, me: &LockIdentity) {
    let Some(lock) = read_session_lock(id).filter(|l| !l.who.same_process(me)) else {
        return;
    };
    let Some(cli) = lock.cli else { return };
    let runs = |pid, started| pid_start_time(pid) == Some(started);
    let owner_gone = !crate::scheduler::pid_alive(lock.who.pid as f64)
        || lock
            .who
            .pid_started_at
            .is_some_and(|at| pid_start_time(lock.who.pid).is_some_and(|now| now != at));
    if !owner_gone || !runs(cli.pid, cli.started_at) {
        return;
    }
    tracing::warn!(target: crate::log::SESSION, id, pid = cli.pid, "ending the CLI that a stopped Claudius left on this chat");
    #[cfg(unix)]
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        let Ok(pid) = libc::pid_t::try_from(cli.pid) else {
            return;
        };
        if !runs(cli.pid, cli.started_at) {
            return;
        }
        // SAFETY: plain kill(2).
        unsafe {
            libc::kill(pid, signal);
        }
        let end = std::time::Instant::now() + std::time::Duration::from_millis(LEFT_CLI_MS);
        while std::time::Instant::now() < end {
            if !crate::scheduler::pid_alive(cli.pid as f64) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// `checkSessionLock(id, self)`: an owner's re-check. `None` while `<id>`'s
/// lock is still `me`'s (a missing one is taken back), else the process
/// that took it over.
pub fn check_session_lock(id: &str, me: &LockIdentity) -> Option<SessionOwner> {
    match read_session_lock(id) {
        None => acquire_session_lock(id, false, me).err().map(|e| e.owner),
        Some(current) if current.who.same_process(me) => None,
        Some(current) => Some(owner_of(&current)),
    }
}

/// `releaseSessionLock(id, self)`: drop `<id>`'s lock if it's still `me`'s
/// (a taker's lock stays).
pub fn release_session_lock(id: &str, me: &LockIdentity) {
    {
        let mut held = held();
        if held.get(id).is_some_and(|who| who.same_process(me)) {
            held.remove(id);
        }
    }
    if read_session_lock(id).is_none_or(|current| !current.who.same_process(me)) {
        return;
    }
    let base = session_locks_dir();
    let file = node_path::resolve(&[&base, &format!("{id}.json")]);
    if !file.starts_with(&format!("{base}/")) {
        return;
    }
    let _ = std::fs::remove_file(&file);
}

/// The TS exit hook: drop every lock this process still holds. The server
/// calls it as it shuts down, after ending its sessions.
pub fn release_all() {
    let all: Vec<(String, LockIdentity)> =
        held().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    for (id, who) in all {
        release_session_lock(&id, &who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lstart_reads_ps_utc_output() {
        assert_eq!(
            parse_lstart("Sat Dec 26 22:55:01 2026\n"),
            Some(1_798_325_701_000.0)
        );
        assert_eq!(
            parse_lstart("Fri Dec  5 09:01:02 2025"),
            Some(1_764_925_262_000.0)
        );
        assert_eq!(parse_lstart(""), None);
        assert_eq!(parse_lstart("Sat Foo 26 22:55:01 2026"), None);
        assert_eq!(parse_lstart("Sat Dec 26 22:55 2026"), None);
        assert_eq!(parse_lstart("Sat Dec 26 22:55:0x 2026"), None);
    }

    #[test]
    fn this_process_has_a_stable_start_time() {
        let pid = i64::from(std::process::id());
        let started = pid_start_time(pid).expect("ps reads our own start");
        assert!(started <= crate::now_ms() as f64);
        assert_eq!(pid_start_time(pid), Some(started));
        assert_eq!(pid_start_time(2_147_483_646), None);
    }

    /// macOS renames the host as networks change; the owner keeps its lock.
    #[test]
    fn a_renamed_host_is_the_same_process() {
        let who = |pid, pid_started_at, host: &str| LockIdentity {
            pid,
            pid_started_at,
            host: host.into(),
        };
        let me = who(7, Some(1000.0), "a");
        assert!(me.same_process(&who(7, Some(1000.0), "b")));
        assert!(!me.same_process(&who(7, Some(2000.0), "a")));
        assert!(!me.same_process(&who(8, Some(1000.0), "a")));
        // No start time to go by: the host must match.
        let unknown = who(7, None, "a");
        assert!(unknown.same_process(&unknown.clone()));
        assert!(!unknown.same_process(&who(7, None, "b")));
    }

    #[test]
    fn the_lock_text_is_the_ts_json() {
        let lock = SessionLock {
            who: LockIdentity {
                pid: 42,
                pid_started_at: None,
                host: "h".into(),
            },
            taken_at: 1_767_225_600_000.0,
            cli: None,
        };
        assert_eq!(
            lock_text(&lock),
            "{\n  \"pid\": 42,\n  \"pidStartedAt\": null,\n  \"host\": \"h\",\n  \"takenAt\": 1767225600000\n}\n"
        );
        assert_eq!(parse_lock(&lock_text(&lock)), Some(lock.clone()));
        let with_cli = SessionLock {
            cli: Some(Cli {
                pid: 43,
                started_at: 1_767_225_601_000.0,
            }),
            ..lock
        };
        assert_eq!(parse_lock(&lock_text(&with_cli)), Some(with_cli));
        assert_eq!(parse_lock("{\"pid\": \"1\", \"host\": \"h\"}"), None);
        assert_eq!(
            parse_lock("{\"pid\": 1.5, \"pidStartedAt\": null, \"host\": \"h\", \"takenAt\": 1}"),
            None
        );
    }
}
