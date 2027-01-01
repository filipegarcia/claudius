//! `lib/server/updater/lock.ts` (GF401): one updater per checkout.
//!
//! Several processes can serve one checkout (the default daemon runs Next
//! and this server side by side), and each has only an in-process guard. So
//! a check or an apply first takes `<root>/.claudius/updater/updater.lock`,
//! the way [`crate::scheduler_lock`] takes `scheduler.lock`: `{pid,
//! startedAt, host, run}`, hard-linked into place, taken over when its
//! process is dead. Both backends read and write the same files.
//!
//! - Within a process the lock is counted: an apply runs its own check, and
//!   a manual check may overlap an apply, as before.
//! - While another process holds it, a request waits and gets that run's
//!   result (`check.json` / `apply.json` next to the lock), as a second
//!   request in one process joins the first. A run that ends without one
//!   (its process died, or it only checked and this is an apply) makes the
//!   request take the lock and run.
//! - A restart keeps it: `restartingAt` goes into the record just before
//!   the restarter starts, and the lock then outlives its process, for
//!   everything that was running at that moment and for at most
//!   [`RESTART_MS`]. The restarted server started later, so it just takes
//!   the lock over.
//!
//! Where the lock can't be written, updates run with the in-process guards
//! only. The folder ignores itself in git, so the lock never makes the tree
//! dirty or ends up in the updater's stash.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::scheduler_lock::{Holder, holder_alive, link_record, take_over};
use crate::{js_num, js_string, now_ms};

pub const LOCK_FILE: &str = "updater.lock";
pub const TAKEOVER_DIR: &str = "updater.lock.takeover";
/// How long a restart may hold the lock after its process is gone.
pub const RESTART_MS: f64 = 5.0 * 60_000.0;
/// How often a waiting request looks again.
pub const POLL_MS: u64 = 250;

/// What a run does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Check,
    Apply,
}

impl Kind {
    /// The file its result goes to.
    fn file(self) -> &'static str {
        match self {
            Kind::Check => "check.json",
            Kind::Apply => "apply.json",
        }
    }
}

/// The lock's record.
#[derive(Clone, Debug)]
struct Record {
    holder: Holder,
    run: String,
    restarting_at: Option<f64>,
}

impl Record {
    /// `JSON.stringify({pid, startedAt, host, run, restartingAt?}) + "\n"`.
    fn to_text(&self) -> String {
        let mut m = Map::new();
        m.insert("pid".into(), js_num(self.holder.pid));
        m.insert("startedAt".into(), js_num(self.holder.started_at));
        m.insert("host".into(), Value::String(self.holder.host.clone()));
        m.insert("run".into(), Value::String(self.run.clone()));
        if let Some(at) = self.restarting_at {
            m.insert("restartingAt".into(), js_num(at));
        }
        format!("{}\n", js_string::stringify(&Value::Object(m)))
    }

    fn parse(text: &str) -> Option<Record> {
        let holder = Holder::parse(text)?;
        let v: Value = serde_json::from_str(text.trim()).ok()?;
        let run = v.get("run").and_then(Value::as_str).unwrap_or_default();
        Some(Record {
            holder,
            run: run.to_owned(),
            restarting_at: v.get("restartingAt").and_then(Value::as_f64),
        })
    }

    /// Whether this record still keeps the process `me` out.
    fn blocks(&self, me: &Holder) -> bool {
        if let Some(at) = self.restarting_at
            && me.started_at <= at
            && (now_ms() as f64 - at).abs() < RESTART_MS
        {
            return true;
        }
        // Our pid without a lease of ours: left by a dead process, or by us.
        self.holder.pid != me.pid && holder_alive(&self.holder)
    }
}

/// This process's hold. `record` is `None` when the lock can't be written.
struct Hold {
    depth: usize,
    record: Option<Record>,
    text: String,
}

/// By install root.
static HOLDS: LazyLock<Mutex<HashMap<String, Hold>>> = LazyLock::new(Mutex::default);

fn holds() -> MutexGuard<'static, HashMap<String, Hold>> {
    HOLDS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn lock_dir(root: &str) -> PathBuf {
    Path::new(root).join(".claudius").join("updater")
}

/// The folder, made when it is missing. It ignores itself in git.
pub(super) fn make_lock_dir(root: &str) -> bool {
    let dir = lock_dir(root);
    let ignore = dir.join(".gitignore");
    std::fs::create_dir_all(&dir).is_ok()
        && (ignore.exists() || std::fs::write(&ignore, "*\n").is_ok())
}

/// Whole or not at all: a temp file, renamed into place.
pub(super) fn replace_file(dir: &Path, name: &str, text: &str) -> bool {
    let tmp = dir.join(format!(
        "{name}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let done = std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, dir.join(name)).is_ok();
    if !done {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// What [`try_take`] found.
enum Take {
    /// The lock (`None`: it can't be written).
    Taken(Option<Record>),
    /// Another process has it: its run (`None`: someone is taking it over).
    Busy(Option<String>),
}

fn try_take(root: &str, me: &Holder) -> Take {
    if !Path::new(root).exists() {
        return Take::Taken(None);
    }
    let dir = lock_dir(root);
    if !make_lock_dir(root) {
        return Take::Taken(None);
    }
    let record = Record {
        holder: me.clone(),
        run: uuid::Uuid::new_v4().to_string(),
        restarting_at: None,
    };
    // Three rounds: a stale lock removed in one is raced for in the next.
    for _ in 0..3 {
        match link_record(&dir, LOCK_FILE, me.pid, &record.to_text()) {
            Ok(true) => return Take::Taken(Some(record)),
            Ok(false) => {}
            Err(()) => return Take::Taken(None),
        }
        let Ok(text) = std::fs::read_to_string(dir.join(LOCK_FILE)) else {
            // Gone between the link and the read: race again.
            continue;
        };
        if let Some(other) = Record::parse(&text)
            && other.blocks(me)
        {
            return Take::Busy(Some(other.run));
        }
        if !take_over(&dir, LOCK_FILE, TAKEOVER_DIR, &text) {
            break;
        }
    }
    Take::Busy(None)
}

/// A run's published result, `Err` for a throw.
fn read_result(root: &str, kind: Kind, run: &str) -> Option<Result<Value, String>> {
    let text = std::fs::read_to_string(lock_dir(root).join(kind.file())).ok()?;
    let v = js_string::parse(&text).ok()?;
    if v.get("run")?.as_str()? != run {
        return None;
    }
    if let Some(Value::String(e)) = v.get("error") {
        return Some(Err(e.clone()));
    }
    v.get("value").cloned().map(Ok)
}

fn release(root: &str, text: &str) {
    let path = lock_dir(root).join(LOCK_FILE);
    if std::fs::read_to_string(&path).is_ok_and(|now| now == text) {
        let _ = std::fs::remove_file(path);
    }
}

/// How [`enter`] came out.
pub enum Turn {
    /// This process holds the lock: run, publish, drop.
    Ours(Lease),
    /// Another process ran it: its result, `Err` for its throw.
    Joined(Result<Value, String>),
}

/// The lock, held for one run; dropping it gives it up (unless the process
/// is restarting).
pub struct Lease {
    root: String,
    kind: Kind,
}

impl Lease {
    /// Leave the result for requests waiting in other processes.
    pub fn publish(&self, result: Result<Value, &String>) {
        let run = match holds().get(&self.root).and_then(|h| h.record.as_ref()) {
            Some(record) => record.run.clone(),
            None => return,
        };
        let mut m = Map::new();
        m.insert("run".into(), Value::String(run));
        match result {
            Ok(value) => m.insert("value".into(), value),
            Err(error) => m.insert("error".into(), Value::String(error.clone())),
        };
        let text = format!("{}\n", js_string::stringify(&Value::Object(m)));
        replace_file(&lock_dir(&self.root), self.kind.file(), &text);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut holds = holds();
        let Some(hold) = holds.get_mut(&self.root) else {
            return;
        };
        hold.depth -= 1;
        if hold.depth > 0 {
            return;
        }
        if let Some(hold) = holds.remove(&self.root)
            && hold.record.is_some_and(|r| r.restarting_at.is_none())
        {
            release(&self.root, &hold.text);
        }
    }
}

/// Take `root`'s updater lock, or wait for the run that has it and return
/// its result.
pub async fn enter(root: &str, kind: Kind) -> Turn {
    let me = Holder::this_process();
    let mut waited_for: Option<String> = None;
    loop {
        if let Some(turn) = look(root, kind, &me, &mut waited_for) {
            return turn;
        }
        tokio::time::sleep(Duration::from_millis(POLL_MS)).await;
    }
}

/// Take `root`'s lock for a change that isn't an update (GF443: publish,
/// revert, sync, delete, app build), so none starts beside it. `None` while
/// another process has it, or this one restarts. A process that waits for
/// this one finds no result of it, and runs then.
pub fn hold(root: &str) -> Option<Lease> {
    let lease = || Lease {
        root: root.to_owned(),
        kind: Kind::Check,
    };
    let mut holds = holds();
    if let Some(ours) = holds.get_mut(root) {
        let restarting = ours
            .record
            .as_ref()
            .is_some_and(|r| r.restarting_at.is_some());
        if restarting {
            return None;
        }
        ours.depth += 1;
        return Some(lease());
    }
    match try_take(root, &Holder::this_process()) {
        Take::Taken(record) => {
            let text = record.as_ref().map(Record::to_text).unwrap_or_default();
            holds.insert(
                root.to_owned(),
                Hold {
                    depth: 1,
                    record,
                    text,
                },
            );
            Some(lease())
        }
        Take::Busy(_) => None,
    }
}

/// One look at the lock: `None` while another process's run goes on.
fn look(root: &str, kind: Kind, me: &Holder, waited_for: &mut Option<String>) -> Option<Turn> {
    let lease = || {
        Turn::Ours(Lease {
            root: root.to_owned(),
            kind,
        })
    };
    let mut holds = holds();
    // One that is restarting takes no new runs: `try_take` finds its record.
    if let Some(ours) = holds.get_mut(root)
        && ours
            .record
            .as_ref()
            .is_none_or(|r| r.restarting_at.is_none())
    {
        ours.depth += 1;
        if ours.record.is_some() {
            // A new run of this kind under the same lock: the last one's
            // result is old.
            let _ = std::fs::remove_file(lock_dir(root).join(kind.file()));
        }
        return Some(lease());
    }
    match try_take(root, me) {
        Take::Taken(record) => {
            let text = record.as_ref().map(Record::to_text).unwrap_or_default();
            if let Some(result) = waited_for
                .as_ref()
                .and_then(|run| read_result(root, kind, run))
            {
                if record.is_some() {
                    release(root, &text);
                }
                return Some(Turn::Joined(result));
            }
            holds.insert(
                root.to_owned(),
                Hold {
                    depth: 1,
                    record,
                    text,
                },
            );
            Some(lease())
        }
        Take::Busy(Some(run)) => {
            let result = read_result(root, kind, &run);
            *waited_for = Some(run);
            result.map(Turn::Joined)
        }
        Take::Busy(None) => None,
    }
}

/// The restarter is about to start: from here the lock outlives this
/// process. `false` takes that back (nothing was started). No lock held: a
/// no-op.
pub fn keep_for_restart(root: &str, restarting: bool) {
    let mut holds = holds();
    let Some(hold) = holds.get_mut(root) else {
        return;
    };
    let Some(record) = hold.record.as_mut() else {
        return;
    };
    record.restarting_at = restarting.then(|| now_ms() as f64);
    let text = record.to_text();
    if replace_file(&lock_dir(root), LOCK_FILE, &text) {
        hold.text = text;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GONE: f64 = i32::MAX as f64;

    fn record(pid: f64, started_at: f64, restarting_at: Option<f64>) -> Record {
        Record {
            holder: Holder {
                pid,
                started_at,
                host: "mbp.local".into(),
            },
            run: "r".into(),
            restarting_at,
        }
    }

    fn root_with(r: &str) -> (tempfile::TempDir, String) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(lock_dir(&root)).unwrap();
        std::fs::write(lock_dir(&root).join(LOCK_FILE), r).unwrap();
        (tmp, root)
    }

    fn taken(root: &str, me: &Holder) -> bool {
        matches!(try_take(root, me), Take::Taken(Some(_)))
    }

    #[test]
    fn the_record_is_the_ts_one() {
        assert_eq!(
            record(42.0, 1_798_323_756_689.0, None).to_text(),
            "{\"pid\":42,\"startedAt\":1798323756689,\"host\":\"mbp.local\",\"run\":\"r\"}\n"
        );
        let text = record(42.0, 7.0, Some(9.0)).to_text();
        assert_eq!(
            text,
            "{\"pid\":42,\"startedAt\":7,\"host\":\"mbp.local\",\"run\":\"r\",\"restartingAt\":9}\n"
        );
        assert_eq!(Record::parse(&text).unwrap().to_text(), text);
        assert!(Record::parse("{half").is_none());
    }

    #[test]
    fn a_live_holder_keeps_it_and_a_dead_or_reused_pid_doesnt() {
        let me = Holder::this_process();
        let mut kid = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = kid.id() as i32;
        let at = crate::scheduler_lock::process_start_ms(pid).unwrap_or(0.0);
        let pid = f64::from(pid);
        let (_t, root) = root_with(&record(pid, at, None).to_text());
        assert!(matches!(try_take(&root, &me), Take::Busy(Some(r)) if r == "r"));
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let (_t, root) = root_with(&record(pid, at - 60_000.0, None).to_text());
            assert!(taken(&root, &me));
        }
        kid.kill().unwrap();
        kid.wait().unwrap();
        for text in [
            record(pid, at, None).to_text(),
            record(GONE, 1.0, None).to_text(),
            record(me.pid, 1.0, None).to_text(),
            "{half".to_owned(),
        ] {
            let (_t, root) = root_with(&text);
            assert!(taken(&root, &me), "{text}");
        }
    }

    #[test]
    fn a_restarting_lock_outlives_its_process_for_older_ones_and_a_while() {
        let now = now_ms() as f64;
        let me = |started_at| Holder {
            started_at,
            ..Holder::this_process()
        };
        let old = me(now - RESTART_MS - 60_000.0);
        let (_t, root) = root_with(&record(GONE, 1.0, Some(now - 1_000.0)).to_text());
        assert!(!taken(&root, &old));
        assert!(taken(&root, &me(now)));
        let expired = record(GONE, 1.0, Some(now - RESTART_MS - 1_000.0));
        let (_t, root) = root_with(&expired.to_text());
        assert!(taken(&root, &old));
    }

    #[tokio::test]
    async fn runs_nest_and_the_last_one_frees_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_string_lossy().into_owned();
        let path = lock_dir(&root).join(LOCK_FILE);
        let Turn::Ours(apply) = enter(&root, Kind::Apply).await else {
            panic!("joined")
        };
        let Turn::Ours(check) = enter(&root, Kind::Check).await else {
            panic!("joined")
        };
        check.publish(Ok(Value::from(7)));
        drop(check);
        assert!(path.exists());
        let run = Record::parse(&std::fs::read_to_string(&path).unwrap())
            .unwrap()
            .run;
        assert_eq!(
            read_result(&root, Kind::Check, &run),
            Some(Ok(Value::from(7)))
        );
        assert_eq!(read_result(&root, Kind::Check, "other"), None);
        keep_for_restart(&root, true);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("restartingAt")
        );
        keep_for_restart(&root, false);
        drop(apply);
        assert!(!path.exists());
        // Kept for a restart: still there, and this process joins its result.
        let Turn::Ours(apply) = enter(&root, Kind::Apply).await else {
            panic!("joined")
        };
        keep_for_restart(&root, true);
        apply.publish(Err(&"boom".to_owned()));
        drop(apply);
        assert!(path.exists());
        assert!(matches!(
            enter(&root, Kind::Apply).await,
            Turn::Joined(Err(e)) if e == "boom"
        ));
    }

    #[tokio::test]
    async fn where_it_cant_be_written_the_run_goes_on() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join(".claudius"), "a file").unwrap();
        let root = tmp.path().to_string_lossy().into_owned();
        assert!(matches!(enter(&root, Kind::Check).await, Turn::Ours(_)));
    }
}
