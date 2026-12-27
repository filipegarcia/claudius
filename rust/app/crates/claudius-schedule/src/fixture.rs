//! [`FixtureScheduleData`]: the page's data from memory, for the tests and
//! the screenshots. It keeps jobs, their runs and the session loops, logs
//! every call, can fail the jobs list, the loops and a create, and can
//! hold the jobs list and a create back (to see "loading…" and
//! "Saving…"). A run's stream is fed by [`FixtureScheduleData::push`].
//!
//! Its times are around [`DEMO_NOW`], and so is the page's clock over it
//! ([`ScheduleData::fixed_now`]): the loops' countdowns, the stale
//! wake-ups and the jobs' next fires read the same at any hour (U36d).

use std::sync::{Arc, Mutex};

use futures::channel::{mpsc, oneshot};
use futures::future::{BoxFuture, FutureExt as _};
use futures::stream::BoxStream;
use serde_json::{Value, json};

use crate::data::{Created, NewJob, ReadOnly, ScheduleData};
use crate::types::{Job, LoopItem, Run};

/// The demo's "now": 2026-12-06 14:30:00 UTC.
pub const DEMO_NOW: f64 = 1_796_567_400_000.0;

/// The workspace the tests and the screenshots show the page on
/// ([`crate::ScheduleScreen::sync`]): the shell fixture's first one. The
/// page reads nothing per workspace.
pub const DEMO_WORKSPACE: &str = "wks_3f2a9c81d0e4";

/// A request the page made.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Jobs,
    Runs(String),
    Loops,
    CancelLoop { session_id: String, loop_id: String },
    Create(NewJob),
    Patch { id: String, patch: Value },
    Delete(String),
    RunNow(String),
    Stream { job_id: String, run_id: String },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Jobs,
    Create,
}

#[derive(Default)]
struct State {
    jobs: Vec<Value>,
    runs: Vec<Value>,
    loops: Vec<Value>,
    calls: Vec<Call>,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    fail_jobs: Option<String>,
    fail_loops: Option<String>,
    fail_create: Option<String>,
    streams: Vec<mpsc::UnboundedSender<String>>,
    next_id: u64,
    read_only: Option<ReadOnly>,
}

/// See the module docs.
#[derive(Clone, Default)]
pub struct FixtureScheduleData {
    state: Arc<Mutex<State>>,
}

fn min(n: f64) -> f64 {
    n * 60_000.0
}

impl FixtureScheduleData {
    /// No jobs, no loops.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Three jobs (one off, one with a skip), runs of every status, and a
    /// cron loop, a wake-up and a quiet hold.
    pub fn demo() -> Self {
        let f = Self::default();
        f.with(|s| {
            s.jobs = vec![
                json!({
                    "id": "job-digest", "name": "Daily commit digest", "cron": "0 9 * * 1-5",
                    "prompt": "Summarize yesterday's commits and post a 3-bullet update.",
                    "model": "claude-sonnet-4-6", "effort": "high",
                    "cwd": "/Users/demo/src/claudius", "enabled": true,
                    "createdAt": DEMO_NOW - min(60.0 * 24.0 * 9.0), "updatedAt": DEMO_NOW - min(90.0),
                    "lastRunAt": DEMO_NOW - min(330.0), "nextRunAt": DEMO_NOW + min(60.0 * 18.5),
                    "lastStatus": "success"
                }),
                json!({
                    "id": "job-deps", "name": "Dependency audit", "cron": "*/15 * * * *",
                    "prompt": "/security-review", "cwd": "/Users/demo/src/claudius",
                    "enabled": true, "createdAt": DEMO_NOW - min(600.0),
                    "updatedAt": DEMO_NOW - min(600.0), "lastRunAt": DEMO_NOW - min(16.0),
                    "nextRunAt": DEMO_NOW - min(1.0), "lastStatus": "running",
                    "lastSkipReason": "previous_run_in_progress", "lastSkipAt": DEMO_NOW - min(1.0)
                }),
                json!({
                    "id": "job-backup", "name": "Weekly notes backup", "cron": "30 18 * * 5",
                    "prompt": "Copy notes/ into the backup folder.", "cwd": "/Users/demo/notes",
                    "enabled": false, "createdAt": DEMO_NOW - min(60.0 * 24.0 * 30.0),
                    "updatedAt": DEMO_NOW - min(60.0 * 24.0 * 3.0)
                }),
            ];
            s.runs = vec![
                json!({"id": "run-d1", "jobId": "job-digest", "startedAt": DEMO_NOW - min(60.0 * 24.0 * 3.0 + 330.0),
                       "endedAt": DEMO_NOW - min(60.0 * 24.0 * 3.0 + 329.0), "status": "error",
                       "note": "session_ended_without_result", "costUsd": 0.0042}),
                json!({"id": "run-d2", "jobId": "job-digest", "startedAt": DEMO_NOW - min(60.0 * 24.0 + 330.0),
                       "endedAt": DEMO_NOW - min(60.0 * 24.0 + 330.0) + 1_000.0, "status": "skipped",
                       "note": "workspace_folder_missing"}),
                json!({"id": "run-d3", "jobId": "job-digest", "startedAt": DEMO_NOW - min(330.0),
                       "endedAt": DEMO_NOW - min(330.0) + 48_250.0, "status": "success", "costUsd": 0.1834,
                       "inputTokens": 18_420, "outputTokens": 1_206,
                       "transcript": [
                           {"type": "ready", "sessionId": "5f0c2a7e"},
                           {"type": "text", "text": "Yesterday: 14 commits on feat/rust-port."},
                           {"type": "result", "subtype": "success", "total_cost_usd": 0.1834}
                       ]}),
                json!({"id": "run-p1", "jobId": "job-deps", "startedAt": DEMO_NOW - min(31.0),
                       "endedAt": DEMO_NOW - min(30.0), "status": "cancelled", "note": "interrupted"}),
                json!({"id": "run-p2", "jobId": "job-deps", "startedAt": DEMO_NOW - min(16.0),
                       "status": "running", "attached": false}),
            ];
            s.loops = vec![
                json!({"kind": "cron", "id": "c7f2", "toolUseId": "toolu_1", "cron": "*/10 * * * *",
                       "humanSchedule": "Every 10 minutes", "delaySeconds": null,
                       "prompt": "Check CI on the open PR and fix what broke.\nThen report.",
                       "recurring": true, "durable": false, "startedAt": DEMO_NOW - min(42.0),
                       "cancelled": false, "sessionId": "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40",
                       "sessionTitle": "Fix the flaky e2e"}),
                json!({"kind": "wakeup", "id": "toolu_2", "toolUseId": "toolu_2", "cron": null,
                       "humanSchedule": null, "delaySeconds": 900,
                       "prompt": "Look at the deploy again", "recurring": false, "durable": false,
                       "startedAt": DEMO_NOW - min(6.0) - 7_000.0, "cancelled": false,
                       "sessionId": "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11", "sessionTitle": null}),
                json!({"kind": "wakeup", "id": "toolu_3", "toolUseId": "toolu_3", "cron": null,
                       "humanSchedule": null, "delaySeconds": 1200,
                       "prompt": "Poll the queue", "recurring": false, "durable": false,
                       "startedAt": DEMO_NOW - min(3.0), "noop": true, "noopStreak": 4,
                       "cancelled": false, "sessionId": "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11",
                       "sessionTitle": "Release watch"}),
            ];
        });
        f
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Every call so far.
    pub fn calls(&self) -> Vec<Call> {
        self.with(|s| s.calls.clone())
    }

    /// The jobs as the fixture holds them now.
    pub fn jobs_json(&self) -> Vec<Value> {
        self.with(|s| s.jobs.clone())
    }

    pub fn set_loops(&self, loops: Vec<Value>) {
        self.with(|s| s.loops = loops);
    }

    pub fn set_runs(&self, runs: Vec<Value>) {
        self.with(|s| s.runs = runs);
    }

    pub fn fail_jobs(&self, e: Option<&str>) {
        self.with(|s| s.fail_jobs = e.map(str::to_owned));
    }

    pub fn fail_loops(&self, e: Option<&str>) {
        self.with(|s| s.fail_loops = e.map(str::to_owned));
    }

    pub fn fail_create(&self, e: Option<&str>) {
        self.with(|s| s.fail_create = e.map(str::to_owned));
    }

    /// U14c1: the schedule is read-only here from the next jobs answer on.
    pub fn set_read_only(&self, r: Option<ReadOnly>) {
        self.with(|s| s.read_only = r);
    }

    /// Holds that kind of answer back until [`Self::release`].
    pub fn hold(&self, gate: Gate) {
        self.with(|s| s.holding.push(gate));
    }

    pub fn release(&self, gate: Gate) {
        let held = self.with(|s| {
            s.holding.retain(|g| *g != gate);
            let (go, keep): (Vec<_>, Vec<_>) = s.held.drain(..).partition(|(g, _)| *g == gate);
            s.held = keep;
            go
        });
        for (_, tx) in held {
            let _ = tx.send(());
        }
    }

    /// Sends `data` on every open run stream.
    pub fn push(&self, data: &str) {
        self.with(|s| {
            s.streams
                .retain(|tx| tx.unbounded_send(data.to_owned()).is_ok())
        });
    }

    fn gate(&self, gate: Gate) -> Option<oneshot::Receiver<()>> {
        self.with(|s| {
            s.holding.contains(&gate).then(|| {
                let (tx, rx) = oneshot::channel();
                s.held.push((gate, tx));
                rx
            })
        })
    }

    fn log(&self, call: Call) {
        self.with(|s| s.calls.push(call));
    }
}

async fn wait(gate: Option<oneshot::Receiver<()>>) {
    if let Some(rx) = gate {
        let _ = rx.await;
    }
}

impl ScheduleData for FixtureScheduleData {
    fn read_only(&self) -> Option<ReadOnly> {
        self.with(|s| s.read_only)
    }

    fn jobs(&self) -> BoxFuture<'static, Result<Vec<Job>, String>> {
        self.log(Call::Jobs);
        let gate = self.gate(Gate::Jobs);
        let this = self.clone();
        async move {
            wait(gate).await;
            this.with(|s| match &s.fail_jobs {
                Some(e) => Err(e.clone()),
                None => Ok(s.jobs.iter().map(Job::from_json).collect()),
            })
        }
        .boxed()
    }

    fn runs(&self, job_id: &str) -> BoxFuture<'static, Option<Vec<Run>>> {
        self.log(Call::Runs(job_id.to_owned()));
        let runs = self.with(|s| {
            s.runs
                .iter()
                .filter(|r| r.get("jobId").and_then(Value::as_str) == Some(job_id))
                .map(Run::from_json)
                .collect()
        });
        async move { Some(runs) }.boxed()
    }

    fn loops(&self) -> BoxFuture<'static, Result<Vec<LoopItem>, String>> {
        self.log(Call::Loops);
        let r = self.with(|s| match &s.fail_loops {
            Some(e) => Err(e.clone()),
            None => Ok(s.loops.iter().map(LoopItem::from_json).collect()),
        });
        async move { r }.boxed()
    }

    fn cancel_loop(&self, session_id: &str, loop_id: &str) -> BoxFuture<'static, bool> {
        self.log(Call::CancelLoop {
            session_id: session_id.to_owned(),
            loop_id: loop_id.to_owned(),
        });
        async move { true }.boxed()
    }

    fn create(&self, job: &NewJob) -> BoxFuture<'static, Created> {
        self.log(Call::Create(job.clone()));
        let gate = self.gate(Gate::Create);
        let this = self.clone();
        let job = job.clone();
        async move {
            wait(gate).await;
            this.with(|s| {
                if let Some(e) = &s.fail_create {
                    return Created::Failed(e.clone());
                }
                s.next_id += 1;
                let mut v = json!({
                    "id": format!("job-new-{}", s.next_id), "name": job.name, "cron": job.cron,
                    "prompt": job.prompt,
                });
                if let Some(m) = &job.model {
                    v["model"] = m.clone().into();
                }
                if let Some(e) = &job.effort {
                    v["effort"] = e.clone().into();
                }
                v["cwd"] = job.cwd.clone().into();
                v["enabled"] = true.into();
                v["createdAt"] = DEMO_NOW.into();
                v["updatedAt"] = DEMO_NOW.into();
                s.jobs.push(v.clone());
                Created::Ok(Box::new(Job::from_json(&v)))
            })
        }
        .boxed()
    }

    fn patch(&self, id: &str, patch: &Value) -> BoxFuture<'static, bool> {
        self.log(Call::Patch {
            id: id.to_owned(),
            patch: patch.clone(),
        });
        let ok = self.with(|s| {
            let Some(job) = s
                .jobs
                .iter_mut()
                .find(|j| j.get("id").and_then(Value::as_str) == Some(id))
            else {
                return false;
            };
            if let (Some(obj), Some(p)) = (job.as_object_mut(), patch.as_object()) {
                for (k, v) in p {
                    obj.insert(k.clone(), v.clone());
                }
            }
            true
        });
        async move { ok }.boxed()
    }

    fn delete(&self, id: &str) -> BoxFuture<'static, bool> {
        self.log(Call::Delete(id.to_owned()));
        let ok = self.with(|s| {
            let before = s.jobs.len();
            s.jobs
                .retain(|j| j.get("id").and_then(Value::as_str) != Some(id));
            s.runs
                .retain(|r| r.get("jobId").and_then(Value::as_str) != Some(id));
            s.jobs.len() != before
        });
        async move { ok }.boxed()
    }

    fn run_now(&self, id: &str) -> BoxFuture<'static, bool> {
        self.log(Call::RunNow(id.to_owned()));
        async move { true }.boxed()
    }

    fn stream(&self, job_id: &str, run_id: &str) -> BoxStream<'static, String> {
        self.log(Call::Stream {
            job_id: job_id.to_owned(),
            run_id: run_id.to_owned(),
        });
        let (tx, rx) = mpsc::unbounded();
        self.with(|s| s.streams.push(tx));
        Box::pin(rx)
    }

    /// The demo's clock: [`DEMO_NOW`], never the wall clock.
    fn fixed_now(&self) -> Option<f64> {
        Some(DEMO_NOW)
    }
}
