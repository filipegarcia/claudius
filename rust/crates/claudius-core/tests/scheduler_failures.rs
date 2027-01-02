//! A scheduled run that ends by an error of Claudius's own leaves its job
//! free: recorded as an error, armed for its next slot, and Run now works.
//! A panic (GF871), and a write or read of the store that fails (GF860).
//!
//! On a paused clock, moved by hand, with the fake CLI. Unlike the TS, where
//! such a job stays in flight until the restart.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use claudius_core::cron::Zone;
use claudius_core::scheduler::{Clock, RunnerOptions, Scheduler, SchedulerConfig, TokioClock};
use serde_json::{Value, json};

/// 2026-12-31T12:00:30Z.
const T0: i64 = 1_798_718_430_000;
const MINUTE: Duration = Duration::from_secs(60);

struct World {
    tmp: tempfile::TempDir,
    clock: Arc<TokioClock>,
    sched: Arc<Scheduler>,
    /// Dropped to let the paused clock's inhibitor end.
    _hold: std::sync::mpsc::Sender<()>,
}

impl World {
    /// One job, due every minute, whose CLI follows `script`.
    fn new(script: Value) -> World {
        let (hold, held) = std::sync::mpsc::channel::<()>();
        tokio::task::spawn_blocking(move || {
            let _ = held.recv();
        });
        let tmp = tempfile::tempdir().unwrap();
        let job = json!({"id": "j", "name": "j", "cron": "* * * * *", "prompt": "p",
            "cwd": tmp.path(), "enabled": true, "createdAt": 1, "updatedAt": 1});
        std::fs::create_dir_all(tmp.path().join("schedule")).unwrap();
        let clock = Arc::new(TokioClock::new(T0 as f64));
        let sched = Scheduler::new(SchedulerConfig {
            root: tmp.path().join("schedule"),
            clock: clock.clone(),
            zone: Zone::Fixed(0),
            runner: RunnerOptions {
                claude_bin: Some(test_bins::fake_claude()),
                env: Some(HashMap::from([
                    ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
                    ("FAKE_CLAUDE_SCRIPT".into(), script.to_string()),
                ])),
            },
            ..SchedulerConfig::default()
        });
        let w = World {
            tmp,
            clock,
            sched,
            _hold: hold,
        };
        std::fs::write(w.at("jobs.json"), json!({"jobs": [job]}).to_string()).unwrap();
        w.sched.boot().unwrap();
        w
    }

    fn at(&self, name: &str) -> PathBuf {
        self.tmp.path().join("schedule").join(name)
    }

    /// To the next minute, and until what is due then is over.
    async fn next_slot(&self) {
        tokio::time::advance(MINUTE).await;
        self.settle().await;
    }

    async fn settle(&self) {
        let mut quiet = 0;
        for _ in 0..3000 {
            tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(10)))
                .await
                .unwrap();
            quiet = match self.sched.debug_state().fires {
                0 => quiet + 1,
                _ => 0,
            };
            if quiet == 5 {
                return;
            }
        }
        panic!("still busy: {:?}", self.sched.debug_state());
    }

    fn job(&self) -> Value {
        let job = self.sched.store().get_job(&Some(json!("j")));
        job.unwrap().unwrap()
    }

    /// The runs' statuses, oldest first.
    fn runs(&self) -> Vec<String> {
        let runs = self.sched.store().list_runs(&Some(json!("j")), 50.0);
        let status = |r: &Value| r["status"].as_str().unwrap().to_owned();
        runs.unwrap().iter().rev().map(status).collect()
    }

    /// Free, and armed for a slot to come.
    fn assert_ready(&self) {
        let st = self.sched.debug_state();
        assert!(st.in_flight.is_empty(), "{st:?}");
        assert!(st.live.iter().all(|l| l.done), "{st:?}");
        let now = self.clock.now_ms();
        let armed = st
            .timers
            .iter()
            .filter(|(_, due, fired)| !fired && *due > now);
        assert_eq!(armed.count(), 1, "{st:?} at {now}");
    }

    async fn run_now(&self) -> bool {
        self.sched.run_now(&Some(json!("j"))).await.is_ok()
    }
}

#[cfg(debug_assertions)]
#[tokio::test(start_paused = true)]
async fn a_run_that_panics_is_an_error_and_the_job_goes_on() {
    let w = World::new(json!({"turns": [{"steps": [{"type": "claudius_test_panic"}]}]}));
    w.next_slot().await;
    w.assert_ready();
    assert_eq!(w.runs(), ["error"]);
    assert_eq!(w.job()["lastStatus"], "error");
    assert!(w.run_now().await);
    w.assert_ready();
    w.next_slot().await;
    w.assert_ready();
    assert_eq!(w.runs(), ["error", "error", "error"]);
}

/// Each write of a run in turn fails once. A run that couldn't be recorded
/// shows as an error; the last write is only the next slot's time.
#[cfg(debug_assertions)]
#[tokio::test(start_paused = true)]
async fn one_failed_write_does_not_stop_the_job() {
    for (nth, shown) in (1..).zip(["error", "error", "error", "error", "success"]) {
        let w = World::new(json!({}));
        w.sched.store().fail_write(nth);
        w.next_slot().await;
        w.assert_ready();
        assert_eq!(w.job()["lastStatus"], shown, "write {nth}");
        assert_eq!(w.runs(), [shown], "write {nth}");
        assert!(w.run_now().await, "write {nth}");
        w.next_slot().await;
        w.assert_ready();
        assert_eq!(w.runs(), [shown, "success", "success"], "write {nth}");

        // Run now says so itself.
        if shown == "error" {
            w.sched.store().fail_write(nth);
            assert!(!w.run_now().await, "write {nth}");
            assert!(w.run_now().await, "write {nth}");
        }
    }
}

/// The same for a run that is skipped.
#[cfg(debug_assertions)]
#[tokio::test(start_paused = true)]
async fn one_failed_write_of_a_skipped_run_does_not_stop_the_job() {
    for nth in 1..=3 {
        let w = World::new(json!({}));
        let mut job = w.job();
        job["cwd"] = json!(w.at("gone"));
        w.sched.store().save_job(job).unwrap();
        w.sched.store().fail_write(nth);
        w.next_slot().await;
        w.assert_ready();
        w.next_slot().await;
        w.assert_ready();
        assert_eq!(w.runs().last().unwrap(), "skipped", "write {nth}");
    }
}

/// The store can't be read when the job is due: it runs at the first slot
/// after that.
#[tokio::test(start_paused = true)]
async fn a_job_due_while_its_file_cannot_be_read_runs_later() {
    let w = World::new(json!({}));
    let good = std::fs::read(w.at("jobs.json")).unwrap();
    std::fs::write(w.at("jobs.json"), "{").unwrap();
    for _ in 0..2 {
        w.next_slot().await;
        w.assert_ready();
    }
    std::fs::write(w.at("jobs.json"), good).unwrap();
    assert!(w.runs().is_empty());
    w.next_slot().await;
    w.assert_ready();
    assert_eq!(w.runs(), ["success"]);
}

/// The history is replaced, never written over: whoever has the old file
/// open still reads all of it, and no temp file is left.
#[tokio::test(start_paused = true)]
async fn the_runs_file_is_replaced_whole() {
    let w = World::new(json!({}));
    assert!(w.run_now().await);
    let dir = w.at("jobs/j");
    let file = dir.join("runs.jsonl");
    let before = std::fs::read(&file).unwrap();
    let open = std::fs::File::open(&file).unwrap();
    let mut run = w.sched.store().list_runs(&Some(json!("j")), 1.0).unwrap();
    run[0]["note"] = json!("changed");
    w.sched.store().update_run(&run[0]).unwrap();
    assert_eq!(std::io::read_to_string(open).unwrap().into_bytes(), before);
    assert_eq!(
        w.sched.store().list_runs(&Some(json!("j")), 1.0).unwrap(),
        run
    );
    let names = std::fs::read_dir(&dir).unwrap().flatten();
    let tmp = names.filter(|e| e.path().extension().is_some_and(|x| x == "tmp"));
    assert_eq!(tmp.count(), 0);
}

/// GP09: while a run goes on, its live events and its transcript are the same
/// messages, held once; the run is recorded with all of them.
#[tokio::test(start_paused = true)]
async fn a_run_in_progress_holds_each_message_once() {
    let say = |n: usize| {
        json!({"type": "assistant", "uuid": format!("a{n}"), "message":
            {"id": format!("m{n}"), "role": "assistant", "content": [{"type": "text", "text": "x"}]}})
    };
    let mut steps: Vec<Value> = (0..20).map(say).collect();
    steps.push(json!({"$delay_ms": 1500}));
    let w = World::new(json!({"turns": [{"steps": steps}]}));
    let sched = w.sched.clone();
    let run = tokio::spawn(async move { sched.run_now(&Some(json!("j"))).await.is_ok() });
    let mut most = (0, 0);
    while !run.is_finished() {
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(10)))
            .await
            .unwrap();
        if let [live] = &w.sched.debug_state().live[..]
            && !live.done
        {
            most = most.max((live.events, live.shared));
        }
    }
    assert!(run.await.unwrap());
    // The first event, `ready`, is not in the transcript.
    assert!(most.0 > 20, "{most:?}");
    assert_eq!(most.1, most.0 - 1);
    let runs = w.sched.store().list_runs(&Some(json!("j")), 1.0).unwrap();
    assert!(runs[0]["transcript"].as_array().unwrap().len() >= most.1);
}
