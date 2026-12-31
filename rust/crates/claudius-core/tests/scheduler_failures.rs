//! A scheduled run that ends by an error of Claudius's own leaves its job
//! free: recorded as an error, armed for its next slot, and Run now works
//! (GF871).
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
