//! GF825: the scheduler against a wall clock that moves without tokio's.
//! tokio's clock stops while the computer sleeps, and a change of the system
//! clock doesn't touch it, so a slot is due by the wall clock.
//!
//! [`TokioClock::jump`] moves the wall clock alone: sleep is a jump ahead.
//! The runtime is paused and an inhibitor keeps it from advancing by itself,
//! so tokio's time passes only where a test says so. The CLI can't launch:
//! each run is recorded (as an error) right away.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use claudius_core::cron::Zone;
use claudius_core::scheduler::{Clock, RunnerOptions, Scheduler, SchedulerConfig, TokioClock};
use claudius_core::scheduler_lock::{Holder, LockState};
use serde_json::{Value, json};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;
/// 2026-10-27T23:00:00Z.
const T0: i64 = 1_793_142_000_000;
/// The next day's 09:00Z.
const NINE: i64 = T0 + 10 * HOUR;
const DAILY: &str = "0 9 * * *";

/// Wall time for the runtime's other tasks, without moving tokio's clock.
async fn real_sleep(ms: u64) {
    tokio::task::spawn_blocking(move || std::thread::sleep(Duration::from_millis(ms)))
        .await
        .unwrap();
}

struct World {
    tmp: tempfile::TempDir,
    clock: Arc<TokioClock>,
    sched: Arc<Scheduler>,
    /// Dropped to let the paused clock's inhibitor end.
    _hold: std::sync::mpsc::Sender<()>,
}

impl World {
    /// Booted at `T0`, with one enabled job per `(id, cron)`.
    fn new(jobs: &[(&str, &str)]) -> World {
        let (hold, held) = std::sync::mpsc::channel::<()>();
        tokio::task::spawn_blocking(move || {
            let _ = held.recv();
        });
        let tmp = tempfile::tempdir().unwrap();
        let jobs: Vec<Value> = jobs
            .iter()
            .map(|(id, cron)| {
                json!({"id": id, "name": id, "cron": cron, "prompt": "p", "cwd": tmp.path(),
                    "enabled": true, "createdAt": 1, "updatedAt": 1})
            })
            .collect();
        std::fs::create_dir_all(tmp.path().join("schedule")).unwrap();
        std::fs::write(
            tmp.path().join("schedule/jobs.json"),
            json!({ "jobs": jobs }).to_string(),
        )
        .unwrap();
        let clock = Arc::new(TokioClock::new(T0 as f64));
        let sched = Scheduler::new(config(&tmp, &clock));
        sched.boot().unwrap();
        World {
            tmp,
            clock,
            sched,
            _hold: hold,
        }
    }

    fn now(&self) -> i64 {
        self.clock.now_ms() as i64
    }

    /// Let everything that is due happen. Real time: a few file writes.
    async fn settle(&self) {
        for _ in 0..200 {
            real_sleep(5).await;
            if self.sched.debug_state().fires == 0 {
                real_sleep(20).await;
                if self.sched.debug_state().fires == 0 {
                    return;
                }
            }
        }
        panic!("still busy: {:?}", self.sched.debug_state());
    }

    /// `ms` of time awake (both clocks), in steps of at most `step`.
    async fn awake_in(&self, ms: i64, step: i64) {
        let mut left = ms;
        while left > 0 {
            let d = left.min(step);
            tokio::time::advance(Duration::from_millis(d as u64)).await;
            self.settle().await;
            left -= d;
        }
    }

    async fn awake(&self, ms: i64) {
        self.awake_in(ms, 10_000).await;
    }

    fn job(&self, id: &str) -> Value {
        self.sched
            .store()
            .get_job(&Some(json!(id)))
            .unwrap()
            .unwrap()
    }

    fn next(&self, id: &str) -> i64 {
        self.job(id)["nextRunAt"].as_i64().unwrap()
    }

    /// When the job's runs started, oldest first; none may be a skip.
    fn runs(&self, id: &str) -> Vec<i64> {
        let mut runs = self
            .sched
            .store()
            .list_runs(&Some(json!(id)), 50.0)
            .unwrap();
        runs.sort_by_key(|r| r["startedAt"].as_i64());
        runs.iter()
            .map(|r| {
                assert_eq!(r["status"], "error", "{r}");
                r["startedAt"].as_i64().unwrap()
            })
            .collect()
    }

    fn jobs_file(&self) -> PathBuf {
        self.tmp.path().join("schedule/jobs.json")
    }
}

fn config(tmp: &tempfile::TempDir, clock: &Arc<TokioClock>) -> SchedulerConfig {
    SchedulerConfig {
        root: tmp.path().join("schedule"),
        clock: clock.clone(),
        zone: Zone::Fixed(0),
        runner: RunnerOptions {
            claude_bin: Some(tmp.path().join("no-such-claude")),
            env: Some(HashMap::new()),
        },
        ..SchedulerConfig::default()
    }
}

#[tokio::test(start_paused = true)]
async fn a_job_due_while_the_computer_slept_runs_within_a_minute_of_waking() {
    let w = World::new(&[("d", DAILY)]);
    assert_eq!(w.next("d"), NINE);
    w.clock.jump(10 * HOUR);
    w.awake(MIN).await;
    let runs = w.runs("d");
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!((NINE..=NINE + 30_000).contains(&runs[0]), "{runs:?}");
    assert_eq!(w.next("d"), NINE + DAY);

    // An hour back: 09:00 comes again, and isn't run again.
    w.clock.jump(-HOUR);
    w.awake_in(2 * HOUR, 5 * MIN).await;
    assert_eq!(w.runs("d"), runs);

    // The next night, asleep from 23:00 to 08:30: on time.
    w.clock.jump(NINE + DAY - 30 * MIN - w.now());
    w.awake_in(31 * MIN, 30_000).await;
    let runs = w.runs("d");
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert!((NINE + DAY..=NINE + DAY + 30_000).contains(&runs[1]));
    assert_eq!(w.next("d"), NINE + 2 * DAY);
}

#[tokio::test(start_paused = true)]
async fn slots_slept_through_give_one_late_run() {
    let w = World::new(&[("h", "0 * * * *")]);
    // 23:00 to 09:20: ten slots passed.
    w.clock.jump(10 * HOUR + 20 * MIN);
    w.awake(MIN).await;
    assert_eq!(w.runs("h").len(), 1);
    assert_eq!(w.next("h"), NINE + HOUR);
    // Then on the hour, as ever.
    w.awake_in(40 * MIN, 30_000).await;
    let runs = w.runs("h");
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert!((NINE + HOUR..=NINE + HOUR + 30_000).contains(&runs[1]));
}

#[tokio::test(start_paused = true)]
async fn a_slot_armed_again_after_the_clock_went_back_is_not_run_again() {
    let w = World::new(&[("d", DAILY)]);
    w.clock.jump(10 * HOUR);
    w.awake(30_000).await;
    assert_eq!(w.runs("d").len(), 1);
    // Back to 08:00, then an edit arms the job: today's 09:00 is next again
    // (`lastRunAt` is in the future, so it anchors nothing), as in the TS.
    w.clock.jump(NINE - HOUR - w.now());
    w.sched.arm(&w.job("d")).unwrap();
    assert_eq!(w.next("d"), NINE);
    w.awake_in(HOUR + MIN, 30_000).await;
    // Its slot is claimed: no second run and no record of one.
    assert_eq!(w.runs("d").len(), 1);
    assert_eq!(w.next("d"), NINE + DAY);
}

#[tokio::test(start_paused = true)]
async fn a_clock_that_was_days_ahead_does_not_hold_the_job_back() {
    let w = World::new(&[("d", DAILY)]);
    w.clock.jump(30 * DAY);
    w.awake(30_000).await;
    assert_eq!(w.runs("d").len(), 1, "due by that clock");
    assert_eq!(w.next("d"), NINE + 30 * DAY);
    // Corrected to the day's 23:01. The timer is at most a day out by
    // tokio's clock, whatever the wall clock says, and arms again then.
    w.clock.jump(-30 * DAY);
    w.awake_in(DAY + 11 * HOUR, 5 * MIN).await;
    let next = w.next("d");
    assert!(next <= w.now() + DAY, "{next}");
    assert_eq!(w.runs("d").len(), 2);
}

#[tokio::test(start_paused = true)]
async fn two_schedulers_with_the_job_armed_run_the_slot_once() {
    let w = World::new(&[("d", DAILY)]);
    assert_eq!(w.sched.lock().state(), LockState::Held);
    // Another process without the lock: its boot arms nothing, but a job
    // edited through it is armed there too.
    let other = Scheduler::with_lock_holder(
        config(&w.tmp, &w.clock),
        Holder {
            pid: 1.0,
            started_at: 1.0,
            host: "other".into(),
        },
    );
    other.boot().unwrap();
    assert!(!other.runs_jobs());
    other.arm(&w.job("d")).unwrap();
    assert_eq!(other.debug_state().timers.len(), 1);

    w.clock.jump(10 * HOUR);
    w.awake(MIN).await;
    assert_eq!(w.runs("d").len(), 1);
    assert_eq!(w.next("d"), NINE + DAY);

    // The owner quits, the clock goes back over the slot, and the other
    // takes the lock: it arms today's 09:00 again and finds it claimed.
    w.sched.shutdown().await;
    w.clock.jump(NINE - HOUR - w.now());
    other.boot().unwrap();
    assert!(other.runs_jobs());
    assert_eq!(w.next("d"), NINE);
    w.awake_in(HOUR + MIN, 30_000).await;
    assert_eq!(w.runs("d").len(), 1);
    assert_eq!(w.next("d"), NINE + DAY);
    other.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn a_job_changed_after_waking_does_not_run_its_old_slot() {
    let w = World::new(&[
        ("edited", DAILY),
        ("off", DAILY),
        ("off-elsewhere", DAILY),
        ("deleted", DAILY),
        ("kept", DAILY),
    ]);
    w.clock.jump(10 * HOUR + MIN);
    let store = w.sched.store();
    let id = |s: &str| Some(json!(s));
    let off = vec![("enabled".to_owned(), Some(json!(false)))];
    let cron = vec![("cron".to_owned(), Some(json!("0 12 * * *")))];
    let edited = store.patch_job(&id("edited"), &cron).unwrap().unwrap();
    w.sched.arm(&edited).unwrap();
    store.patch_job(&id("off"), &off).unwrap();
    w.sched.disarm(&id("off"));
    // By another process: this one's timer is still set.
    store.patch_job(&id("off-elsewhere"), &off).unwrap();
    w.sched.delete_job(&id("deleted"));
    store.delete_job(&id("deleted")).unwrap();
    w.awake(MIN).await;
    for j in ["edited", "off", "off-elsewhere", "deleted"] {
        assert_eq!(w.runs(j), [0i64; 0], "{j}");
    }
    assert_eq!(w.runs("kept").len(), 1);
    assert_eq!(w.next("edited"), NINE + 3 * HOUR);
}

#[tokio::test(start_paused = true)]
async fn quitting_before_the_late_run_leaves_the_slot_to_nobody() {
    let w = World::new(&[("d", DAILY)]);
    w.clock.jump(10 * HOUR + MIN);
    w.sched.shutdown().await;
    w.awake(MIN).await;
    assert_eq!(w.runs("d"), [0i64; 0]);
    // The next start arms the next slot; the missed one isn't caught up.
    let again = Scheduler::new(config(&w.tmp, &w.clock));
    again.boot().unwrap();
    w.awake(MIN).await;
    assert_eq!(w.runs("d"), [0i64; 0]);
    assert_eq!(w.next("d"), NINE + DAY);
    again.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn one_task_waits_for_all_jobs_and_none_when_nothing_is_armed() {
    let metrics = tokio::runtime::Handle::current().metrics();
    let before = metrics.num_alive_tasks();
    let w = World::new(&[
        ("a", DAILY),
        ("b", "0 10 * * *"),
        ("c", "0 0 29 2 *"),
        ("e", "30 9 * * *"),
    ]);
    // The inhibitor (a blocking task) may or may not count: compare with
    // the same world with nothing armed.
    let armed = metrics.num_alive_tasks();
    assert_eq!(w.sched.debug_state().timers.len(), 4);

    // Waiting writes nothing: `jobs.json` isn't touched again.
    let written = std::fs::metadata(w.jobs_file())
        .unwrap()
        .modified()
        .unwrap();
    w.awake(10 * MIN).await;
    assert_eq!(
        std::fs::metadata(w.jobs_file())
            .unwrap()
            .modified()
            .unwrap(),
        written
    );

    for id in ["a", "b", "c", "e"] {
        w.sched.disarm(&Some(json!(id)));
    }
    w.settle().await;
    let idle = metrics.num_alive_tasks();
    assert_eq!(armed, idle + 1, "from {before}");

    // And it starts again with the next armed job.
    w.sched.arm(&w.job("a")).unwrap();
    assert_eq!(metrics.num_alive_tasks(), idle + 1);
    w.clock.jump(10 * HOUR);
    w.awake(MIN).await;
    assert_eq!(w.runs("a").len(), 1);
}
