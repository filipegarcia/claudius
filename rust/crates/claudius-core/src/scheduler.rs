//! `lib/server/scheduler.ts`: runs the jobs of [`crate::scheduler_store`]
//! on their cron, one process-wide [`Scheduler`] ([`scheduler()`]).
//!
//! - [`Scheduler::boot`] arms every enabled job, once per process.
//! - [`Scheduler::arm`] computes the next slot with
//!   [`cron::next_fire_after_in`], anchored on `lastRunAt` (CC 2.1.299: no
//!   repeat or early fire in the hour daylight saving ends repeats), patches
//!   it in as `nextRunAt` and sets one timer per job, at most 24 h out. A
//!   timer that wakes more than 250 ms before its slot (the cap) re-arms.
//! - A timer is due by the wall clock or by tokio's, whichever says so first
//!   (GF825). tokio's stops while the computer sleeps, where Node's timers
//!   keep counting on macOS, so one task ([`Scheduler::tick`]) waits for all
//!   the timers, at most [`WALL_STEP`] at a time, and compares both clocks.
//!   It ends when no timer is left to wait for. tokio's clock still counts
//!   for a wall clock that was days ahead and is set right: the job re-arms
//!   within 24 h, as in TS.
//! - A timer that fires reads the job as stored now and runs it if it is
//!   still enabled. The run re-arms from the store when it ends.
//! - Missed slots are not caught up: a job has a timer for its next slot
//!   only, and a run re-arms from the slot after the one it started in.
//! - One run per job at a time: a fire while the job's run is in flight
//!   records a `skipped` run (`previous_run_in_progress`) and re-arms. So
//!   does a fire whose job's folder is gone
//!   (`workspace_folder_missing`, CC 2.1.302). Either way the reason is
//!   also stamped on the job (`lastSkipReason` / `lastSkipAt`, which the
//!   next run that actually starts clears), and a missing folder reaches
//!   the notification bus once per new reason.
//! - [`Scheduler::boot`] first recovers the runs an earlier Claudius left
//!   `running` ([`Scheduler::recover_interrupted_runs`], CC 2.1.302).
//! - A run is a single-turn query (`permissionMode: "auto"`,
//!   `permissionPrompts: "none"`, the job's cwd and model). Each SDK message
//!   goes to the run's transcript as `{type: "sdk", message}` and to the
//!   run's live subscribers; the finished run (status, note, cost, tokens)
//!   is written over the `running` record, and reported through
//!   [`SchedulerConfig::on_run_finished`] (`main` sets [`record_on_bus`],
//!   the notification bus, as TS calls it). Its live buffer stays
//!   replayable for 5 s after it ends. A stream that ends with no result
//!   message is an error (`session_ended_without_result`), and the `running`
//!   record carries the process's pid, so another Claudius can tell a run
//!   whose owner died from one still going.
//! - A job's `effort` (CC 2.1.312) goes to the run's options when truthy.
//!
//! Time comes from a [`Clock`] (`Date.now()`) and waits are tokio's, so a
//! test drives both on the paused clock, or moves the wall clock alone
//! ([`TokioClock`]); run ids come from [`SchedulerConfig::run_id`]
//! (`randomUUID()`).
//!
//! TS boots this in `instrumentation.ts` whenever Next starts, and every
//! schedule route calls `boot()` too. Here it is on by default as well
//! (G07d), and `main` turns it off for `--no-scheduler` or
//! `CLAUDIUS_SCHEDULER=0|false|no|off` ([`enabled_by_env`], [`enabled`]).
//! Two schedulers on one `jobs.json` would run every job twice, so the Next
//! behind the Rust front door must be started with
//! `CLAUDIUS_RUST_SCHEDULER=1`, which makes `scheduler.ts` skip its own
//! `boot()` and arm no timers.
//!
//! Any other pair of processes on one store (the desktop app's Next, this
//! server, the native app's engine) is kept apart by the owner lock
//! (U14c1, [`crate::scheduler_lock`]): [`Scheduler::boot`] takes
//! `scheduler.lock` first and arms nothing while another live process holds
//! it, [`Scheduler::retry_until_owner`] asks again every 30 s, and
//! [`Scheduler::shutdown`] gives it up. A job a route creates or edits is
//! still armed by the process that answered it, as before the lock (the
//! slot claim keeps the two from both running a slot).
//!
//! Differences:
//! - a job's `cwd` that isn't a string is no cwd (Node throws on spawn), and
//!   a `prompt` that isn't a string is sent as its `String()` (the SDK
//!   would take it for a message stream);
//! - a result's `total_cost_usd` / token counts that aren't numbers count
//!   as 0 (JS `+=` would concatenate or coerce them);
//! - an `arm` that fails outside a caller (boot, the 24 h re-arm) is logged
//!   (TS leaves an unhandled rejection), and a failed boot doesn't stop the
//!   server (TS's `register()` rejects, skipping the rest of it);
//! - [`Scheduler::shutdown`] (SIGTERM) stops the timers and ends the
//!   in-flight runs; TS has no shutdown;
//! - the process start time an unstamped interrupted run is judged against
//!   is read once, when the first scheduler is built
//!   ([`SchedulerConfig::process_started_at`]), where TS reads
//!   `process.uptime()` at each boot. Node has no portable equivalent in
//!   Rust, and `main` builds the scheduler as it starts;
//! - the HMR probe for a stale instance (`pickScheduler`'s `recordSkip`
//!   check) has no counterpart: there is one [`scheduler`] per process.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use claudius_agent::query::QueryHandle;
use claudius_agent::{AgentError, Options, Query, folder, js};
use futures::FutureExt;
use serde_json::{Map, Value, json};
use tokio::task::AbortHandle;

use crate::cron::{self, Zone};
use crate::js_num;
use crate::log::SCHEDULER as LOG;
use crate::schedule_skip::{
    LastToolCalls, RUN_ENDED_WITHOUT_RESULT, RUN_INTERRUPTED, SKIP_FOLDER_MISSING,
    SKIP_PREVIOUS_RUN, question_run_note, result_run_note, run_note_text, track_last_tool_calls,
};
use crate::scheduler_lock::{Acquire, Holder, LockState, SchedulerLock};
use crate::scheduler_store::{JobPatch, JsValue, SchedulerStore, StoreError, prop, strict_eq};

/// `MAX_TIMEOUT_MS`: a timer is set at most a day out, then re-armed.
pub const MAX_TIMEOUT_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
/// How early a timer may wake and still fire (`fireAt > Date.now() + 250`).
pub const EARLY_WAKE_MS: f64 = 250.0;
/// The longest wait before the wall clock is looked at again (GF825): how
/// late a slot that passed in the computer's sleep may be noticed after it.
pub const WALL_STEP: Duration = Duration::from_secs(30);
/// How long a finished run's live buffer stays replayable.
pub const LIVE_LINGER_MS: u64 = 5000;
/// Node's timer limit: a delay past it (or below 1 ms) is 1 ms.
const NODE_TIMEOUT_MAX: f64 = 2_147_483_647.0;

/// When this process started, for [`SchedulerConfig::process_started_at`]:
/// read the first time it is asked for (`main` builds the scheduler as it
/// starts), where TS computes it per boot from `process.uptime()`.
pub fn process_started_ms() -> f64 {
    static AT: OnceLock<f64> = OnceLock::new();
    *AT.get_or_init(|| crate::now_ms() as f64)
}

/// `pidAlive(pid)`: `process.kill(pid, 0)`, which only probes. EPERM means
/// it exists but isn't ours, so it counts as alive; any other failure
/// (ESRCH, or Node's range check on a pid that isn't an int32) doesn't.
#[cfg(unix)]
pub fn pid_alive(pid: f64) -> bool {
    let Some(p) = (pid.fract() == 0.0)
        .then_some(pid as i64)
        .and_then(|p| i32::try_from(p).ok())
    else {
        return false;
    };
    if unsafe { libc::kill(p, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
pub fn pid_alive(_pid: f64) -> bool {
    false
}

/// `Date.now()`.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> f64;
}

/// The wall clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> f64 {
        crate::now_ms() as f64
    }
}

/// Wait until `delay` has passed by `clock` or by tokio's clock, whichever
/// comes first: a wait of hours that counts the computer's sleep, as Node's
/// timers do on macOS. Looks at `clock` every [`WALL_STEP`].
/// Counted from the call, not from the first poll.
pub fn wall_sleep(
    clock: Arc<dyn Clock>,
    delay: Duration,
) -> impl Future<Output = ()> + Send + 'static {
    let deadline = tokio::time::Instant::now() + delay;
    let due_ms = clock.now_ms() + delay.as_secs_f64() * 1000.0;
    async move {
        while let Some(left) = left_until(
            due_ms,
            deadline,
            clock.now_ms(),
            tokio::time::Instant::now(),
        ) {
            tokio::time::sleep(left.min(WALL_STEP)).await;
        }
    }
}

/// How long until the wall clock says `due_ms` or tokio's says `deadline`,
/// whichever is nearer; `None` once either does.
fn left_until(
    due_ms: f64,
    deadline: tokio::time::Instant,
    now_ms: f64,
    now: tokio::time::Instant,
) -> Option<Duration> {
    if now_ms >= due_ms || now >= deadline {
        return None;
    }
    let wall = Duration::from_millis((due_ms - now_ms).ceil() as u64);
    Some(wall.min(deadline - now))
}

/// `base_ms` plus the tokio time elapsed since it was made, in whole ms:
/// on a paused runtime, the clock tests move with `tokio::time::advance`.
/// [`TokioClock::jump`] moves it alone, as a night of sleep (tokio's clock
/// stops then, on macOS and Linux) or a change of the system clock does.
pub struct TokioClock {
    base_ms: f64,
    start: tokio::time::Instant,
    jumped_ms: AtomicI64,
}

impl TokioClock {
    pub fn new(base_ms: f64) -> TokioClock {
        TokioClock {
            base_ms,
            start: tokio::time::Instant::now(),
            jumped_ms: AtomicI64::new(0),
        }
    }

    /// Set this clock `by_ms` ahead (back, when negative) of where it is,
    /// leaving tokio's where it is.
    pub fn jump(&self, by_ms: i64) {
        self.jumped_ms.fetch_add(by_ms, Ordering::SeqCst);
    }
}

impl Clock for TokioClock {
    fn now_ms(&self) -> f64 {
        self.base_ms
            + self.start.elapsed().as_millis() as f64
            + self.jumped_ms.load(Ordering::SeqCst) as f64
    }
}

/// How runs launch the CLI: the binary (`None`: the SDK's lookup) and its
/// environment (`None`: inherited).
#[derive(Clone, Debug, Default)]
pub struct RunnerOptions {
    pub claude_bin: Option<PathBuf>,
    pub env: Option<HashMap<String, String>>,
}

/// `notificationBus.recordSchedulerEvent(job.cwd, runId, job.id, event)`:
/// a run ended, or a fire was skipped for a new `workspace_folder_missing`
/// (not a repeat of it, nor `previous_run_in_progress`). `event` is `{type:
/// "run_finished", status, costUsd?, note?}`.
#[derive(Clone, Debug)]
pub struct RunFinished {
    pub cwd: JsValue,
    pub run_id: String,
    pub job_id: JsValue,
    pub event: Value,
}

/// The production [`SchedulerConfig::on_run_finished`]: hand it to the
/// process's [`NotificationBus`](crate::notification_bus::NotificationBus),
/// as TS's `void notificationBus.recordSchedulerEvent(...)` does. A `cwd`
/// that isn't a string maps to no workspace (TS's `Map` lookup misses), so
/// nothing is recorded. A job id that isn't a string is recorded as its
/// `String()`, where TS binds the raw value (`null` / `undefined` as NULL);
/// only a hand-edited `jobs.json` has one.
pub fn record_on_bus(f: RunFinished) {
    let Some(Value::String(cwd)) = &f.cwd else {
        return;
    };
    let job_id = match &f.job_id {
        Some(Value::String(id)) => id.clone(),
        other => js::to_string(other.as_ref()),
    };
    crate::notification_bus::NotificationBus::global()
        .record_scheduler_event(cwd, &f.run_id, &job_id, &f.event);
}

pub type RunIdFn = Arc<dyn Fn(&JsValue) -> String + Send + Sync>;
pub type RunFinishedFn = Arc<dyn Fn(RunFinished) + Send + Sync>;
/// A live-run subscriber. It's called with the scheduler's state locked:
/// it must not call back into the scheduler (send the event on instead).
pub type RunSubscriber = Arc<dyn Fn(&Value) + Send + Sync>;

pub struct SchedulerConfig {
    /// The store's root (`~/.claude/claudius/schedule`).
    pub root: PathBuf,
    pub clock: Arc<dyn Clock>,
    /// The zone cron fields resolve in (the process's own).
    pub zone: Zone,
    /// A run's id from its job's id (a random UUID).
    pub run_id: RunIdFn,
    pub runner: RunnerOptions,
    pub on_run_finished: Option<RunFinishedFn>,
    /// `Date.now() - Math.round(process.uptime() * 1000)`: an unstamped run
    /// that started before this counts as interrupted.
    pub process_started_at: f64,
}

impl Default for SchedulerConfig {
    fn default() -> SchedulerConfig {
        SchedulerConfig {
            root: SchedulerStore::default_root(),
            clock: Arc::new(SystemClock),
            zone: Zone::Local,
            run_id: Arc::new(|_| uuid::Uuid::new_v4().to_string()),
            runner: RunnerOptions::default(),
            on_run_finished: None,
            process_started_at: process_started_ms(),
        }
    }
}

/// One armed job, waited for by [`Scheduler::tick`].
struct Timer {
    seq: u64,
    /// When it's due by the wall clock, and by tokio's.
    due_ms: f64,
    deadline: tokio::time::Instant,
    fired: bool,
    wake: Wake,
}

/// What [`Scheduler::on_timer`] is called with: the job as it was armed,
/// and its slot.
#[derive(Clone)]
struct Wake {
    id: JsValue,
    stored: Value,
    fire_at: f64,
}

#[derive(Default)]
struct LiveRun {
    /// Shared with the run's [`Outcome::transcript`] (GP09).
    events: Vec<Arc<Value>>,
    subscribers: Vec<(u64, RunSubscriber)>,
    done: bool,
    linger_until: Option<f64>,
    linger: Option<AbortHandle>,
}

#[derive(Default)]
struct State {
    /// By [`key_of`] the job id, like the TS `Map` keyed by the id itself.
    timers: HashMap<String, Timer>,
    /// [`Scheduler::tick`]'s task, while a timer waits.
    ticker: Option<AbortHandle>,
    /// The jobs with a run in flight (the per-job mutex).
    in_flight: HashSet<String>,
    /// Live run buffers, by run id.
    live_runs: HashMap<String, LiveRun>,
    /// The in-flight runs' queries, by run id (for [`Scheduler::shutdown`]).
    queries: HashMap<String, QueryHandle>,
    stopped: bool,
}

/// The `fire`s in progress, and a wakeup for when there are none.
#[derive(Default)]
struct Fires {
    count: AtomicUsize,
    idle: tokio::sync::Notify,
}

/// Counts a `fire` in progress while alive.
struct Firing(Arc<Fires>);

impl Firing {
    fn new(fires: &Arc<Fires>) -> Firing {
        fires.count.fetch_add(1, Ordering::SeqCst);
        Firing(fires.clone())
    }
}

impl Drop for Firing {
    fn drop(&mut self) {
        if self.0.count.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.idle.notify_waiters();
        }
    }
}

/// What a test reads off the scheduler between steps.
#[doc(hidden)]
#[derive(Debug)]
pub struct DebugState {
    /// `(key, due, fired)` per timer.
    pub timers: Vec<(String, f64, bool)>,
    pub in_flight: Vec<String>,
    pub live: Vec<LiveSnapshot>,
    /// `fire`s in progress.
    pub fires: usize,
}

#[doc(hidden)]
#[derive(Debug)]
pub struct LiveSnapshot {
    pub run_id: String,
    pub events: usize,
    /// Of these, the ones the run's transcript holds too, not a copy.
    pub shared: usize,
    pub done: bool,
    pub subscribers: usize,
    pub linger_until: Option<f64>,
}

pub struct Scheduler {
    store: SchedulerStore,
    clock: Arc<dyn Clock>,
    zone: Zone,
    run_id: RunIdFn,
    runner: Mutex<RunnerOptions>,
    on_run_finished: Mutex<Option<RunFinishedFn>>,
    state: Mutex<State>,
    process_started_at: f64,
    /// What [`Scheduler::boot`] settled as, `None` until it runs. Held
    /// across the boot, so a route that boots waits for the recovery
    /// instead of appending a run the rewrite could drop (TS awaits one
    /// shared `bootPromise`).
    boot_state: Mutex<Option<Result<(), StoreError>>>,
    fires: Arc<Fires>,
    seq: AtomicU64,
    /// Held from reading a stored job to setting its timer, so the timer
    /// always follows the newest one read. Taken before `state`, never inside
    /// [`Scheduler::arm`].
    arming: Mutex<()>,
    /// Tells [`Scheduler::tick`] that the timers changed.
    timers_changed: tokio::sync::Notify,
    /// `scheduler.lock` next to `jobs.json` (U14c1): boot runs the jobs only
    /// while this process holds it.
    lock: SchedulerLock,
    /// Run the jobs whoever holds the lock (`CLAUDIUS_APP_SCHEDULER=1`).
    forced: AtomicBool,
    /// [`Scheduler::retry_until_owner`]'s task.
    retry: Mutex<Option<AbortHandle>>,
    /// Whether [`Scheduler::boot_in_background`]'s boot isn't over yet.
    starting: tokio::sync::watch::Sender<bool>,
}

/// The process-wide scheduler (`globalThis.__claudiusScheduler`), on
/// [`SchedulerStore::default_root`]: make it after the home overrides.
pub fn scheduler() -> &'static Arc<Scheduler> {
    static S: OnceLock<Arc<Scheduler>> = OnceLock::new();
    S.get_or_init(|| Scheduler::new(SchedulerConfig::default()))
}

static ENABLED: AtomicBool = AtomicBool::new(true);

/// U14c1: the header a read-only `/api/schedule/**` answer carries (the
/// native app's engine while another process runs the jobs, or with its
/// scheduler off): `elsewhere` or `off`.
pub const READ_ONLY_HEADER: &str = "x-claudius-scheduler";

/// Whether this process runs scheduled jobs: set by `main` from
/// `--no-scheduler` / [`enabled_by_env`]. A route that boots the scheduler
/// (the TS ones all call `boot()`) must check it first. On unless `main`
/// turns it off, which it does before it serves anything.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::SeqCst);
}

/// `CLAUDIUS_SCHEDULER`: `0`, `false`, `no` or `off` (any case, trimmed)
/// turn the scheduler off (G07d). Unset, or any other value, leaves it on.
pub fn enabled_by_env(raw: Option<&str>) -> bool {
    !raw.map(|v| js::trim(v).to_ascii_lowercase())
        .is_some_and(|v| matches!(v.as_str(), "0" | "false" | "no" | "off"))
}

/// A job id as a timer / in-flight key: `undefined`, or its JSON.
fn key_of(id: &JsValue) -> String {
    match id {
        None => "undefined".to_owned(),
        Some(v) => js::stringify(v),
    }
}

/// `!!job.enabled` (`job` not `null`).
fn enabled_job(job: &Value) -> bool {
    job.as_object()
        .and_then(|o| o.get("enabled"))
        .is_some_and(js::truthy)
}

/// The expression cron-parser parses for a job's `cron`: a string as is, a
/// falsy value as `""` (its every-minute default); `None` for anything
/// else, which it throws on.
fn cron_text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.clone()),
        None => Some(String::new()),
        Some(v) if !js::truthy(v) => Some(String::new()),
        Some(_) => None,
    }
}

/// Node's `setTimeout` delay: below 1 ms or past 2^31 - 1, it's 1 ms.
fn node_delay(ms: f64) -> f64 {
    if (1.0..=NODE_TIMEOUT_MAX).contains(&ms) {
        ms
    } else {
        1.0
    }
}

/// A result's `total_cost_usd ?? 0` (non-numbers as 0).
fn number(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

/// `Number(v)` as a relational operator coerces it (`run.startedAt <
/// processStartedAt`): `undefined` is NaN (every comparison false), `null`
/// 0, a string its numeric value, an array or object its `String()`.
fn to_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => js::to_number(s),
        Some(v) => js::to_number(&js::to_string(Some(v))),
    }
}

fn truthy_number(n: f64) -> bool {
    n != 0.0 && !n.is_nan()
}

/// How far a run came, for [`Scheduler::fire`] to clean up after it.
#[derive(Clone, Default)]
struct Progress {
    /// Its job is in `in_flight` on its account.
    holds: bool,
    /// Its record, once it's in the runs file.
    record: Option<Arc<Value>>,
}

/// The note of a run that ended by an error of ours. Not in the TS.
const RUN_FAILED_INSIDE: &str = "Claudius hit an internal error during this run";

/// What a run gathers from its query.
struct Outcome {
    transcript: Vec<Arc<Value>>,
    cost_usd: f64,
    input_tokens: f64,
    output_tokens: f64,
    status: &'static str,
    note: Option<Value>,
    /// `sawResult`: a stream that ends without one didn't finish.
    saw_result: bool,
    /// CC 2.1.347 — tool calls in the latest main-thread assistant message
    /// that made any, to tell whether a denied `AskUserQuestion` ended the run.
    last_tool_calls: LastToolCalls,
}

impl Outcome {
    /// Fold an SDK message: track top-level assistant tool calls (CC 2.1.347),
    /// and on `result`, sum cost/tokens and classify `needs_input` (CC 2.1.347)
    /// or `error` (CC 2.1.337 `is_error` / non-success `subtype`).
    fn count(&mut self, msg: &Value) {
        match msg.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                self.last_tool_calls =
                    track_last_tool_calls(std::mem::take(&mut self.last_tool_calls), msg);
            }
            Some("result") => {
                self.saw_result = true;
                self.cost_usd += number(msg.get("total_cost_usd"));
                let usage = msg.get("usage");
                self.input_tokens += number(usage.and_then(|u| u.get("input_tokens")));
                self.output_tokens += number(usage.and_then(|u| u.get("output_tokens")));
                if let Some(question) = question_run_note(msg, &self.last_tool_calls) {
                    self.status = "needs_input";
                    self.note = Some(json!(question));
                } else if let Some(failure) = result_run_note(msg) {
                    self.status = "error";
                    self.note = Some(json!(failure));
                } else if let Some(subtype) = msg.get("subtype")
                    && js::truthy(subtype)
                    && subtype.as_str() != Some("success")
                {
                    self.status = "error";
                    self.note = Some(subtype.clone());
                }
            }
            _ => {}
        }
    }
}

/// [`Scheduler::subscribe_run`]'s unsubscribe: call it, or drop it.
pub struct RunUnsubscribe {
    target: Option<(Weak<Scheduler>, String, u64)>,
}

impl RunUnsubscribe {
    pub fn unsubscribe(mut self) {
        self.release();
    }

    fn release(&mut self) {
        if let Some((sched, run_id, sub)) = self.target.take()
            && let Some(sched) = sched.upgrade()
            && let Some(buf) = sched.state().live_runs.get_mut(&run_id)
        {
            buf.subscribers.retain(|(id, _)| *id != sub);
        }
    }
}

impl Drop for RunUnsubscribe {
    fn drop(&mut self) {
        self.release();
    }
}

impl Scheduler {
    pub fn new(config: SchedulerConfig) -> Arc<Scheduler> {
        let root = config.root;
        Arc::new(Scheduler {
            store: SchedulerStore::new(root.clone(), config.clock.clone()),
            clock: config.clock,
            zone: config.zone,
            run_id: config.run_id,
            runner: Mutex::new(config.runner),
            on_run_finished: Mutex::new(config.on_run_finished),
            state: Mutex::new(State::default()),
            process_started_at: config.process_started_at,
            boot_state: Mutex::new(None),
            fires: Arc::default(),
            seq: AtomicU64::new(0),
            arming: Mutex::new(()),
            timers_changed: tokio::sync::Notify::new(),
            lock: SchedulerLock::new(root),
            forced: AtomicBool::new(false),
            retry: Mutex::new(None),
            starting: tokio::sync::watch::Sender::new(false),
        })
    }

    /// A scheduler whose lock is held for `holder` instead of this process
    /// (tests: two "processes" on one store).
    #[doc(hidden)]
    pub fn with_lock_holder(config: SchedulerConfig, holder: Holder) -> Arc<Scheduler> {
        let root = config.root.clone();
        let mut s = Scheduler::new(config);
        Arc::get_mut(&mut s).expect("just built").lock = SchedulerLock::with_holder(root, holder);
        s
    }

    /// The owner lock ([`crate::scheduler_lock`]).
    pub fn lock(&self) -> &SchedulerLock {
        &self.lock
    }

    /// Run the jobs even while another process holds the lock
    /// (`CLAUDIUS_APP_SCHEDULER=1`): the lock is still taken when it's free.
    pub fn set_forced(&self, on: bool) {
        self.forced.store(on, Ordering::SeqCst);
    }

    /// Whether this scheduler runs the jobs: forced, or it holds the lock
    /// (or the lock couldn't be read or written, which runs them as before
    /// the lock). `false` before the first [`Scheduler::boot`].
    pub fn runs_jobs(&self) -> bool {
        self.forced.load(Ordering::SeqCst)
            || matches!(self.lock.state(), LockState::Held | LockState::Unlocked)
    }

    /// The job store (`listJobs`, `getJob`, `saveJob`, `listRuns` are
    /// re-exported on the TS scheduler). Routes write through this one so
    /// they share its lock.
    pub fn store(&self) -> &SchedulerStore {
        &self.store
    }

    pub fn set_runner(&self, runner: RunnerOptions) {
        *lock(&self.runner) = runner;
    }

    pub fn set_on_run_finished(&self, f: Option<RunFinishedFn>) {
        *lock(&self.on_run_finished) = f;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// `boot()`: once per scheduler, recover the runs an earlier process
    /// left behind, then arm every enabled job. A `null` entry throws in
    /// the arm loop (recovery skips it), after the jobs before it were
    /// armed. CC 2.1.328: a failed boot is NOT cached, so once `jobs.json`
    /// is fixed the next caller retries and arms jobs without a restart.
    ///
    /// U14c1: first the owner lock. While another live process holds it
    /// (and this one isn't forced), boot arms nothing and recovers nothing,
    /// and isn't cached: the next boot asks again. A preview server
    /// (`CLAUDIUS_SCHEDULER_DISABLED=1`, which arms nothing) doesn't take it.
    pub fn boot(self: &Arc<Self>) -> Result<(), StoreError> {
        let mut settled = lock(&self.boot_state);
        if matches!(&*settled, Some(Ok(()))) {
            return Ok(());
        }
        if std::env::var("CLAUDIUS_SCHEDULER_DISABLED").as_deref() != Ok("1")
            && self.lock.try_acquire() == Acquire::Elsewhere
            && !self.forced.load(Ordering::SeqCst)
        {
            return Ok(());
        }
        let r = self.boot_once();
        if r.is_ok() {
            *settled = Some(Ok(()));
        } else {
            *settled = None;
        }
        r
    }

    /// [`Self::boot`] on a thread of its own, then `then` with its answer:
    /// it reads every job's runs, too much for an app's main thread. Until
    /// both are through [`Self::started`] waits. Call it inside a tokio
    /// runtime.
    pub fn boot_in_background(
        self: &Arc<Self>,
        then: impl FnOnce(&Arc<Self>, Result<(), StoreError>) + Send + 'static,
    ) {
        /// Says so after a panic too.
        struct Over(Arc<Scheduler>);
        impl Drop for Over {
            fn drop(&mut self) {
                self.0.starting.send_replace(false);
            }
        }
        self.starting.send_replace(true);
        let over = Over(self.clone());
        tokio::task::spawn_blocking(move || {
            let r = over.0.boot();
            then(&over.0, r);
        });
    }

    /// Waits for [`Self::boot_in_background`], if it is under way: before
    /// that, [`Self::runs_jobs`] says nothing.
    pub async fn started(&self) {
        let mut starting = self.starting.subscribe();
        let _ = starting.wait_for(|s| !*s).await;
    }

    fn boot_once(self: &Arc<Self>) -> Result<(), StoreError> {
        let jobs = self.store.list_jobs()?;
        self.recover_interrupted_runs(&jobs)?;
        for job in jobs {
            if job.is_null() {
                return Err(StoreError::reading_null("enabled"));
            }
            if enabled_job(&job)
                && let Err(e) = self.arm(&job)
            {
                tracing::error!(target: LOG, "[scheduler] arm failed {} {e}", key_of(&prop(&job, "id")));
            }
        }
        Ok(())
    }

    /// `recoverInterruptedRuns(jobs)` (CC 2.1.302): a run still `running`
    /// whose owner is gone becomes `error` / `interrupted` with no
    /// `endedAt` (when it died is unknown), and a job whose latest run was
    /// recovered gets `lastStatus: "error"` so the Schedule page stops
    /// showing it live. The owner is gone unless the run is live here, is
    /// stamped with this process's pid, is stamped with another pid that is
    /// still alive (another Claudius on the same store), or — unstamped —
    /// started after this process did.
    fn recover_interrupted_runs(&self, jobs: &[Value]) -> Result<(), StoreError> {
        for job in jobs {
            // A `null` job throws on `job.id` inside the `try`: skipped.
            if job.is_null() {
                continue;
            }
            let id = prop(job, "id");
            let Ok(runs) = self.store.list_runs(&id, 50.0) else {
                continue;
            };
            let mut recovered_latest = false;
            for run in runs {
                if run.is_null() {
                    // `run.status` off a `null` line isn't in the `try`.
                    return Err(StoreError::reading_null("status"));
                }
                if prop(&run, "status").as_ref().and_then(Value::as_str) != Some("running") {
                    continue;
                }
                if !self.owner_gone(&run) {
                    continue;
                }
                let mut next: Map<String, Value> = js::entries(&run).into_iter().collect();
                next.insert("status".into(), json!("error"));
                next.insert("note".into(), json!(RUN_INTERRUPTED));
                self.store.update_run(&Value::Object(next))?;
                if strict_eq(
                    prop(&run, "startedAt").as_ref(),
                    prop(job, "lastRunAt").as_ref(),
                ) {
                    recovered_latest = true;
                }
            }
            if recovered_latest
                && prop(job, "lastStatus").as_ref().and_then(Value::as_str) == Some("running")
                && !self.state().in_flight.contains(&key_of(&id))
            {
                let patch: JobPatch = vec![("lastStatus".to_owned(), Some(json!("error")))];
                self.store.patch_job(&id, &patch)?;
            }
        }
        Ok(())
    }

    /// `ownerGone(run)`.
    fn owner_gone(&self, run: &Value) -> bool {
        let id = prop(run, "id");
        if let Some(Value::String(id)) = &id
            && self.state().live_runs.contains_key(id)
        {
            return false;
        }
        match prop(run, "pid") {
            Some(Value::Number(n)) => {
                let pid = n.as_f64().unwrap_or(f64::NAN);
                if pid == f64::from(std::process::id()) {
                    return false;
                }
                !pid_alive(pid)
            }
            _ => to_number(prop(run, "startedAt").as_ref()) < self.process_started_at,
        }
    }

    /// `recordSkip(job, runId, reason)`: a `skipped` run and the job-level
    /// reason the Schedule page's banner explains. A missing folder also
    /// reaches the notification inbox, once per new reason.
    fn record_skip(&self, job: &Value, run_id: &str, reason: &str) -> Result<(), StoreError> {
        let id = prop(job, "id");
        let at = self.clock.now_ms();
        let mut skipped = Map::new();
        skipped.insert("id".into(), json!(run_id));
        if let Some(job_id) = &id {
            skipped.insert("jobId".into(), job_id.clone());
        }
        skipped.insert("startedAt".into(), js_num(at));
        skipped.insert("endedAt".into(), js_num(at));
        skipped.insert("status".into(), json!("skipped"));
        skipped.insert("note".into(), json!(reason));
        self.store.append_run(&Value::Object(skipped))?;
        let before = self.store.get_job(&id)?;
        let patch: JobPatch = vec![
            ("lastSkipReason".to_owned(), Some(json!(reason))),
            ("lastSkipAt".to_owned(), Some(js_num(at))),
        ];
        self.store.patch_job(&id, &patch)?;
        // `before?.lastSkipReason !== reason`: a job that keeps skipping for
        // the same reason notifies once.
        let said = before
            .as_ref()
            .filter(|b| !b.is_null())
            .and_then(|b| prop(b, "lastSkipReason"));
        if reason == SKIP_FOLDER_MISSING && !strict_eq(said.as_ref(), Some(&json!(reason))) {
            let notify = lock(&self.on_run_finished).clone();
            if let Some(notify) = notify {
                notify(RunFinished {
                    cwd: prop(job, "cwd"),
                    run_id: run_id.to_owned(),
                    job_id: id,
                    event: json!({
                        "type": "run_finished",
                        "status": "skipped",
                        "note": run_note_text(reason),
                    }),
                });
            }
        }
        Ok(())
    }

    /// `folderExists(cwd)`: the job's `cwd` is a directory. A `cwd` that
    /// isn't a string doesn't reach `fs.stat` in TS either (it throws,
    /// inside the `try`). One that doesn't answer in time doesn't exist.
    async fn folder_exists(job: &Value) -> bool {
        match prop(job, "cwd") {
            Some(Value::String(cwd)) => folder::ask_async(cwd.into(), folder::ANSWER)
                .await
                .is_ok_and(|m| m.is_dir()),
            _ => false,
        }
    }

    /// `arm(job)`: replace the job's timer with one for its next slot,
    /// recorded as `nextRunAt`; none when it's disabled, has no next slot,
    /// or was deleted or disabled in the store.
    pub fn arm(self: &Arc<Self>, job: &Value) -> Result<(), StoreError> {
        if job.is_null() {
            return Err(StoreError::reading_null("id"));
        }
        let id = prop(job, "id");
        let key = key_of(&id);
        self.disarm_key(&key);
        if !enabled_job(job) {
            return Ok(());
        }
        if std::env::var("CLAUDIUS_SCHEDULER_DISABLED").as_deref() == Ok("1") {
            return Ok(());
        }
        let Some(fire_at) = self.next_fire_after(job) else {
            return Ok(());
        };
        let patch: JobPatch = vec![("nextRunAt".to_owned(), Some(json!(fire_at)))];
        // Only the field arming owns: the stored job may have changed.
        let Some(stored) = self.store.patch_job(&id, &patch)?.filter(enabled_job) else {
            return Ok(());
        };
        self.set_timer(id, stored, fire_at as f64);
        Ok(())
    }

    /// The job's timer for `fire_at`, in place of any it has.
    fn set_timer(self: &Arc<Self>, id: JsValue, stored: Value, fire_at: f64) {
        let key = key_of(&id);
        let now = self.clock.now_ms();
        let delay = node_delay((fire_at - now).clamp(0.0, MAX_TIMEOUT_MS));
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        let mut st = self.state();
        if st.stopped {
            return;
        }
        let timer = Timer {
            seq,
            due_ms: now + delay,
            deadline: tokio::time::Instant::now() + Duration::from_millis(delay as u64),
            fired: false,
            wake: Wake {
                id,
                stored,
                fire_at,
            },
        };
        tracing::debug!(target: LOG, "[scheduler] armed {key} at {now} due {} fire {fire_at}", now + delay);
        // A timer set meanwhile is replaced, not left waiting beside it.
        st.timers.insert(key, timer);
        // A task whose runtime is gone is finished too.
        if st.ticker.as_ref().is_none_or(AbortHandle::is_finished) {
            st.ticker = Some(tokio::spawn(self.clone().tick()).abort_handle());
        } else {
            self.timers_changed.notify_one();
        }
    }

    /// Wait for the timers and wake each when it's due, until none is left
    /// waiting ([`Scheduler::arm`] starts another task then).
    async fn tick(self: Arc<Self>) {
        loop {
            let mut due = Vec::new();
            let mut wait = WALL_STEP;
            {
                let mut st = self.state();
                let now_ms = self.clock.now_ms();
                let now = tokio::time::Instant::now();
                let mut waiting = false;
                for (key, t) in st.timers.iter().filter(|(_, t)| !t.fired) {
                    waiting = true;
                    match left_until(t.due_ms, t.deadline, now_ms, now) {
                        Some(left) => wait = wait.min(left),
                        None => due.push((t.deadline, t.seq, key.clone(), t.wake.clone())),
                    }
                }
                if !waiting {
                    // Under the lock `arm` decides under, so no timer is missed.
                    st.ticker = None;
                    return;
                }
            }
            if due.is_empty() {
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = self.timers_changed.notified() => {}
                }
                continue;
            }
            due.sort_by_key(|(deadline, seq, ..)| (*deadline, *seq));
            for (_, seq, key, w) in due {
                // One job's panic must not stop the others' timers.
                let woken = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    self.on_timer(&key, seq, w.id, w.stored, w.fire_at);
                }));
                if woken.is_err() {
                    tracing::error!(target: LOG, "[scheduler] timer panicked {key}");
                }
            }
        }
    }

    /// `nextFireAfter(job.cron, job.lastRunAt)`.
    fn next_fire_after(&self, job: &Value) -> Option<i64> {
        let cron = cron_text(prop(job, "cron").as_ref())?;
        let anchor = match prop(job, "lastRunAt") {
            Some(Value::Number(n)) => n.as_f64(),
            _ => None,
        };
        cron::next_fire_after_in(&cron, anchor, self.clock.now_ms(), None, self.zone)
    }

    /// The timer's callback: re-arm when it woke early (the 24 h cap),
    /// else fire the job as stored now if it's still enabled.
    fn on_timer(self: &Arc<Self>, key: &str, seq: u64, id: JsValue, stored: Value, fire_at: f64) {
        let arming = lock(&self.arming);
        match self.state().timers.get_mut(key) {
            Some(t) if t.seq == seq => t.fired = true,
            _ => return,
        }
        if fire_at > self.clock.now_ms() + EARLY_WAKE_MS {
            if let Err(e) = self.arm(&stored) {
                tracing::error!(target: LOG, "[scheduler] arm failed {key} {e}");
            }
            return;
        }
        match self.store.get_job(&id) {
            Ok(Some(job)) if enabled_job(&job) => {
                let firing = Firing::new(&self.fires);
                let this = self.clone();
                let key = key.to_owned();
                tokio::spawn(async move {
                    let _firing = firing;
                    if let Err(e) = this.fire(job, true, Some(fire_at)).await {
                        tracing::error!(target: LOG, "[scheduler] fire failed {key} {e}");
                    }
                });
            }
            Ok(_) => {}
            Err(e) => {
                tracing::error!(target: LOG, "[scheduler] fire failed {key} {e}");
                drop(arming);
                self.rearm_after_failure(stored, Some(fire_at));
            }
        }
    }

    /// After a job was changed in the store: set or clear its timer from the
    /// job as stored now, not as one request wrote it. Two changes whose
    /// timers are set in the other order still end with the last one's
    /// (`withJobsLock` keeps the order in TS).
    pub fn sync_timer(self: &Arc<Self>, id: &JsValue) -> Result<(), StoreError> {
        let _arming = lock(&self.arming);
        match self.store.get_job(id)? {
            Some(job) if enabled_job(&job) => self.arm(&job),
            _ => {
                self.disarm(id);
                Ok(())
            }
        }
    }

    /// `rearmFromStore`: re-arm the job as stored, if it still is and is
    /// enabled.
    fn rearm_from_store(self: &Arc<Self>, id: &JsValue) -> Result<(), StoreError> {
        let _arming = lock(&self.arming);
        match self.store.get_job(id)? {
            Some(job) if enabled_job(&job) => self.arm(&job),
            _ => Ok(()),
        }
    }

    /// [`Self::rearm_from_store`], and when the store can't be read or
    /// written, the job as it was: the store may be fine by its next slot,
    /// where it's read again. Without it one failure stops the job until the
    /// restart (GF860).
    fn rearm_after_failure(self: &Arc<Self>, mut job: Value, slot_ms: Option<f64>) {
        let id = prop(&job, "id");
        let Err(e) = self.rearm_from_store(&id) else {
            return;
        };
        tracing::error!(target: LOG, "[scheduler] arm failed {} {e}", key_of(&id));
        // Past the slot that just fired, or it would be due again at once.
        let last = prop(&job, "lastRunAt").and_then(|v| v.as_f64());
        if let (Value::Object(job), Some(slot)) = (&mut job, slot_ms) {
            job.insert("lastRunAt".into(), js_num(last.unwrap_or(0.0).max(slot)));
        }
        let _arming = lock(&self.arming);
        if let Some(fire_at) = self.next_fire_after(&job) {
            self.set_timer(id, job, fire_at as f64);
        }
    }

    /// `disarm(jobId)`.
    pub fn disarm(&self, id: &JsValue) {
        self.disarm_key(&key_of(id));
    }

    fn disarm_key(&self, key: &str) {
        let mut st = self.state();
        if st.timers.remove(key).is_some() {
            if st.timers.values().all(|t| t.fired) {
                // Nothing left to wait for: the task ends.
                self.timers_changed.notify_one();
            }
            tracing::debug!(target: LOG, "[scheduler] disarmed {key} at {}", self.clock.now_ms());
        }
    }

    /// `scheduler.deleteJob(jobId)`: only the timer (the store's
    /// `delete_job` removes the job).
    pub fn delete_job(&self, id: &JsValue) {
        self.disarm(id);
    }

    /// `runNow(jobId)`: run the job now, enabled or not, without re-arming;
    /// the run's id once it ends, `None` when there's no such job.
    pub async fn run_now(self: &Arc<Self>, id: &JsValue) -> Result<Option<String>, StoreError> {
        let Some(job) = self.store.get_job(id)?.filter(js::truthy) else {
            return Ok(None);
        };
        let _firing = Firing::new(&self.fires);
        self.fire(job, false, None).await.map(Some)
    }

    /// `fire(job, reArm, slotMs)`: one run of the job. `slot_ms` is the cron
    /// slot a timer fired for (`None` for Run now).
    ///
    /// Not as TS: whatever ends a run early, a failed write (GF860) or a
    /// panic (GF871), the job shows it, and is free for its next slot and
    /// Run now.
    async fn fire(
        self: &Arc<Self>,
        job: Value,
        re_arm: bool,
        slot_ms: Option<f64>,
    ) -> Result<String, StoreError> {
        let id = prop(&job, "id");
        let run_id = (self.run_id)(&id);
        let progress = Mutex::new(Progress::default());
        let run = self.run_job(&job, re_arm, slot_ms, &run_id, &progress);
        let res = match AssertUnwindSafe(run).catch_unwind().await {
            Ok(Ok(id)) => return Ok(id),
            // A job TS can't run at all, e.g. one whose id is a number:
            // left as it leaves it.
            Ok(Err(e @ (StoreError::Js { .. } | StoreError::Escape(_)))) => return Err(e),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                tracing::error!(target: LOG, "[scheduler] run panicked {}", key_of(&id));
                Ok(run_id.clone())
            }
        };
        let Progress { holds, record } = lock(&progress).clone();
        let left = self.state().queries.remove(&run_id);
        if let Some(cli) = left {
            cli.close().await;
        }
        if holds {
            self.end_live_run(&key_of(&id), &run_id);
        }
        // Best effort from here on.
        let mut job = job;
        if let Some(Value::Object(mut record)) = record.map(Arc::unwrap_or_clone) {
            let note = match &res {
                Err(e) => format!("Claudius couldn't save this run: {}", e.message()),
                Ok(_) => RUN_FAILED_INSIDE.to_owned(),
            };
            record.insert("endedAt".into(), js_num(self.clock.now_ms()));
            record.insert("status".into(), json!("error"));
            record.insert("note".into(), json!(note));
            let started_at = record.get("startedAt").cloned();
            let record = Value::Object(record);
            let recorded = self.store.list_runs(&id, f64::INFINITY);
            let recorded = recorded.is_ok_and(|all| {
                let this = json!(run_id);
                all.iter().any(|r| r.get("id") == Some(&this))
            });
            let _ = match recorded {
                true => self.store.update_run(&record),
                false => self.store.append_run(&record),
            };
            let failed: JobPatch = vec![
                ("lastRunAt".to_owned(), started_at.clone()),
                ("lastStatus".to_owned(), Some(json!("error"))),
            ];
            let _ = self.store.patch_job(&id, &failed);
            // For its next slot if the store can't be read below.
            if let (Value::Object(job), Some(at)) = (&mut job, started_at) {
                job.insert("lastRunAt".into(), at);
            }
        }
        if re_arm {
            self.rearm_after_failure(job, slot_ms);
        }
        res
    }

    /// [`Self::fire`]'s run, which leaves in `progress` how far it came.
    async fn run_job(
        self: &Arc<Self>,
        job: &Value,
        re_arm: bool,
        slot_ms: Option<f64>,
        run_id: &str,
        progress: &Mutex<Progress>,
    ) -> Result<String, StoreError> {
        let id = prop(job, "id");
        let key = key_of(&id);
        let run_id = run_id.to_owned();

        // CC 2.1.341 — one run per slot across every Claudius process sharing
        // ~/.claude/claudius/schedule. A process that loses the claim records
        // nothing and re-arms anchored on the slot itself.
        if let Some(slot) = slot_ms
            && !self.store.claim_slot(&id, slot)
        {
            let _arming = lock(&self.arming);
            if let Some(current) = self.store.get_job(&id)?
                && enabled_job(&current)
            {
                let prev = prop(&current, "lastRunAt")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let mut anchored = current;
                if let Value::Object(obj) = &mut anchored {
                    obj.insert("lastRunAt".into(), js_num(prev.max(slot)));
                }
                self.arm(&anchored)?;
            }
            return Ok(run_id);
        }

        let mut record = Map::new();
        record.insert("id".into(), json!(run_id));
        if let Some(job_id) = &id {
            record.insert("jobId".into(), job_id.clone());
        }

        if !self.state().in_flight.insert(key.clone()) {
            self.record_skip(job, &run_id, SKIP_PREVIOUS_RUN)?;
            if re_arm {
                self.rearm_from_store(&id)?;
            }
            return Ok(run_id);
        }
        lock(progress).holds = true;
        // CC 2.1.302 — the folder is only checked when the job is saved; one
        // deleted since then used to read as a failed run, not "didn't
        // start". The job counts as in flight while it's checked, as in TS.
        let exists = Self::folder_exists(job).await;
        if self.state().stopped {
            // Shut down meanwhile: nothing may start, and nothing is known
            // about the folder.
            self.state().in_flight.remove(&key);
            lock(progress).holds = false;
            return Ok(run_id);
        }
        if !exists {
            self.state().in_flight.remove(&key);
            lock(progress).holds = false;
            self.record_skip(job, &run_id, SKIP_FOLDER_MISSING)?;
            if re_arm {
                self.rearm_from_store(&id)?;
            }
            return Ok(run_id);
        }

        let started_at = self.clock.now_ms();
        record.insert("startedAt".into(), js_num(started_at));
        record.insert("status".into(), json!("running"));
        // Lets boot-time recovery tell a run whose process died from one a
        // live Claudius owns.
        record.insert("pid".into(), js_num(f64::from(std::process::id())));
        record.insert("transcript".into(), json!([]));
        let started = Arc::new(Value::Object(record.clone()));
        lock(progress).record = Some(started.clone());
        self.store.append_run(&started)?;
        drop(started);
        // A run started: any earlier "didn't start" reason no longer applies.
        let running: JobPatch = vec![
            ("lastRunAt".to_owned(), Some(js_num(started_at))),
            ("lastStatus".to_owned(), Some(json!("running"))),
            ("lastSkipReason".to_owned(), None),
            ("lastSkipAt".to_owned(), None),
        ];
        self.store.patch_job(&id, &running)?;

        // Open the live buffer before any output, so a subscriber that
        // connects right away sees the whole run.
        self.state()
            .live_runs
            .insert(run_id.clone(), LiveRun::default());
        let ready = json!({"type": "ready", "sessionId": run_id});
        self.broadcast_run(&run_id, Arc::new(ready));

        let mut out = Outcome {
            transcript: Vec::new(),
            cost_usd: 0.0,
            input_tokens: 0.0,
            output_tokens: 0.0,
            status: "success",
            note: None,
            saw_result: false,
            last_tool_calls: LastToolCalls::default(),
        };
        let ended = self.run_query(job, &run_id, &mut out).await;
        // Cut off by [`Scheduler::shutdown`] before its result: recorded as
        // TS's `recoverInterruptedRuns` would at the next start, and not
        // announced. The abort itself is ours, so no outcome quotes it.
        let stopped = self.state().stopped;
        let interrupted = stopped && !out.saw_result;
        match ended {
            _ if interrupted => {
                out.status = "error";
                out.note = Some(json!(RUN_INTERRUPTED));
            }
            Err(_) if stopped => {}
            // CC 2.1.302 — a session that stopped without a final result
            // didn't complete; the "success" default would call it done.
            Ok(()) if !out.saw_result => {
                out.status = "error";
                out.note = Some(json!(RUN_ENDED_WITHOUT_RESULT));
            }
            Ok(()) => {}
            Err(e) => {
                let message = e.to_string();
                // CC 2.1.337 — after an `is_error` result the SDK also throws
                // (CLI exits 1). Keep the result's reason; the exit message
                // says less.
                // CC 2.1.347 — likewise a run that already ended on a question
                // stays `needs_input`.
                if out.status != "needs_input" {
                    if out.status != "error" || out.note.is_none() {
                        out.note = Some(json!(message));
                    }
                    out.status = "error";
                }
                let ev = Arc::new(json!({"type": "error", "message": message}));
                out.transcript.push(ev.clone());
                self.broadcast_run(&run_id, ev);
            }
        }
        self.end_live_run(&key, &run_id);
        lock(progress).holds = false;

        let ended_at = self.clock.now_ms();
        record.insert("endedAt".into(), js_num(ended_at));
        record.insert("status".into(), json!(out.status));
        if let Some(note) = &out.note {
            record.insert("note".into(), note.clone());
        }
        for (k, n) in [
            ("costUsd", out.cost_usd),
            ("inputTokens", out.input_tokens),
            ("outputTokens", out.output_tokens),
        ] {
            if truthy_number(n) {
                record.insert(k.into(), js_num(n));
            }
        }
        let transcript = out.transcript.iter().map(|ev| Value::clone(ev));
        record.insert("transcript".into(), Value::Array(transcript.collect()));
        drop(out.transcript);
        let record = Arc::new(Value::Object(record));
        lock(progress).record = Some(record.clone());
        self.store.update_run(&record)?;
        // A patch, not the job read at the start: an edit or a delete made
        // during the run sticks.
        let finished: JobPatch = vec![
            ("lastRunAt".to_owned(), Some(js_num(started_at))),
            ("lastStatus".to_owned(), Some(json!(out.status))),
        ];
        self.store.patch_job(&id, &finished)?;
        lock(progress).record = None;
        drop(record);

        let notify = lock(&self.on_run_finished).clone();
        if let Some(notify) = notify.filter(|_| !interrupted) {
            let mut event = Map::new();
            event.insert("type".into(), json!("run_finished"));
            event.insert("status".into(), json!(out.status));
            if truthy_number(out.cost_usd) {
                event.insert("costUsd".into(), js_num(out.cost_usd));
            }
            // Readable text, not the raw reason code.
            if let Some(note) = out.note.filter(js::truthy) {
                let text = match &note {
                    Value::String(n) => json!(run_note_text(n)),
                    other => other.clone(),
                };
                event.insert("note".into(), text);
            }
            notify(RunFinished {
                cwd: prop(job, "cwd"),
                run_id: run_id.clone(),
                job_id: id.clone(),
                event: Value::Object(event),
            });
        }

        if re_arm {
            self.rearm_from_store(&id)?;
        }
        Ok(run_id)
    }

    /// The run's single-turn query, its messages into `out`.
    async fn run_query(
        &self,
        job: &Value,
        run_id: &str,
        out: &mut Outcome,
    ) -> Result<(), AgentError> {
        let runner = lock(&self.runner).clone();
        let options = Options {
            cwd: match prop(job, "cwd") {
                Some(Value::String(cwd)) => Some(PathBuf::from(cwd)),
                _ => None,
            },
            model: prop(job, "model")
                .filter(js::truthy)
                .map(|m| js::to_string(Some(&m))),
            // CC 2.1.312 — the job's effort level, when one was picked.
            effort: prop(job, "effort")
                .filter(js::truthy)
                .map(|e| js::to_string(Some(&e))),
            // No `can_use_tool`: an unattended run can't ask. `auto` plus
            // `permissionPrompts: "none"` denies what isn't pre-approved
            // right away instead of leaving the turn on a prompt.
            permission_mode: Some("auto".into()),
            permission_prompts: Some("none".into()),
            path_to_claude_code_executable: runner.claude_bin,
            env: runner.env,
            ..Default::default()
        };
        let prompt = match prop(job, "prompt") {
            Some(Value::String(p)) => p,
            other => js::to_string(other.as_ref()),
        };
        let mut q = Query::spawn_prompt(&prompt, options).await?;
        let handle = q.handle();
        self.state()
            .queries
            .insert(run_id.to_owned(), handle.clone());
        let res = loop {
            match q.next().await {
                None => break Ok(()),
                Some(Err(e)) => break Err(e),
                Some(Ok(msg)) => {
                    // From the tests' CLI. Debug builds only: a release build
                    // has no such switch.
                    #[cfg(debug_assertions)]
                    if msg["type"] == "claudius_test_panic" {
                        panic!("asked for by a test");
                    }
                    let had_result = out.saw_result;
                    out.count(&msg);
                    // A failure first reported once we stopped the CLI is the
                    // stop's doing, not the run's own result.
                    if !had_result && out.status == "error" && self.state().stopped {
                        out.saw_result = false;
                    }
                    let ev = Arc::new(json!({"type": "sdk", "message": msg}));
                    out.transcript.push(ev.clone());
                    self.broadcast_run(run_id, ev);
                }
            }
        };
        self.state().queries.remove(run_id);
        handle.close().await;
        res
    }

    /// The run's `finally`: the job is free again, and the live buffer is
    /// done and goes away after [`LIVE_LINGER_MS`].
    fn end_live_run(self: &Arc<Self>, key: &str, run_id: &str) {
        let mut st = self.state();
        st.in_flight.remove(key);
        let this = self.clone();
        let id = run_id.to_owned();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(LIVE_LINGER_MS);
        let task = tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
            this.state().live_runs.remove(&id);
        });
        let until = self.clock.now_ms() + LIVE_LINGER_MS as f64;
        match st.live_runs.get_mut(run_id) {
            Some(buf) => {
                buf.done = true;
                buf.linger_until = Some(until);
                buf.linger = Some(task.abort_handle());
            }
            None => task.abort(),
        }
    }

    fn broadcast_run(&self, run_id: &str, ev: Arc<Value>) {
        let mut st = self.state();
        let Some(buf) = st.live_runs.get_mut(run_id) else {
            return;
        };
        for (_, sub) in &buf.subscribers {
            // A subscriber's failure is its own.
            let _ = std::panic::catch_unwind(AssertUnwindSafe(|| sub(&ev)));
        }
        buf.events.push(ev);
    }

    /// `subscribeRun(runId, fn)`: replay the run's events to `f`, then
    /// forward new ones while it runs. A run that isn't live (finished
    /// over 5 s ago, or unknown) gets one `{type: "error", message:
    /// "run_not_live"}`.
    pub fn subscribe_run(self: &Arc<Self>, run_id: &str, f: RunSubscriber) -> RunUnsubscribe {
        let none = RunUnsubscribe { target: None };
        let mut st = self.state();
        let Some(buf) = st.live_runs.get_mut(run_id) else {
            drop(st);
            f(&json!({"type": "error", "message": "run_not_live"}));
            return none;
        };
        for ev in &buf.events {
            f(ev);
        }
        if buf.done {
            return none;
        }
        let sub = self.seq.fetch_add(1, Ordering::SeqCst);
        buf.subscribers.push((sub, f));
        RunUnsubscribe {
            target: Some((Arc::downgrade(self), run_id.to_owned(), sub)),
        }
    }

    /// `isRunLive(runId)`: the run is still going.
    pub fn is_run_live(&self, run_id: &str) -> bool {
        self.state().live_runs.get(run_id).is_some_and(|b| !b.done)
    }

    /// `isRunAttached(runId)`: still going, and someone is watching (CC
    /// 2.1.221's attached / unattended background job).
    pub fn is_run_attached(&self, run_id: &str) -> bool {
        self.state()
            .live_runs
            .get(run_id)
            .is_some_and(|b| !b.done && !b.subscribers.is_empty())
    }

    /// Stop: no more timers, and the in-flight runs' CLIs are ended (a run
    /// without its result yet is recorded as [`RUN_INTERRUPTED`]); waits up
    /// to 5 s for them to finish.
    pub async fn shutdown(&self) {
        // The closes have limits of their own.
        self.close_runs().await;
        let _ = tokio::time::timeout(Duration::from_secs(5), self.runs_ended()).await;
        // The runs have ended: the next Claudius may take the jobs over.
        self.release_lock();
    }

    /// The parts of [`Scheduler::shutdown`] for a caller with one limit for
    /// everything it stops: this until it has ended or the time is up, then,
    /// once no CLI is left, [`Scheduler::release_lock`].
    pub async fn stop(&self) {
        self.close_runs().await;
        self.runs_ended().await;
    }

    pub fn release_lock(&self) {
        self.lock.release();
    }

    async fn close_runs(&self) {
        if let Some(t) = lock(&self.retry).take() {
            t.abort();
        }
        let queries: Vec<QueryHandle> = {
            let mut st = self.state();
            st.stopped = true;
            st.timers.clear();
            if let Some(t) = st.ticker.take() {
                t.abort();
            }
            for buf in st.live_runs.values_mut() {
                if let Some(t) = buf.linger.take() {
                    t.abort();
                }
            }
            st.queries.values().cloned().collect()
        };
        futures::future::join_all(queries.iter().map(|q| q.close())).await;
    }

    async fn runs_ended(&self) {
        loop {
            let woken = self.fires.idle.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            if self.fires.count.load(Ordering::SeqCst) == 0 {
                return;
            }
            woken.await;
        }
    }

    /// While another process holds the lock, [`Scheduler::boot`] again every
    /// `every` (U14c1: 30 s) until this one runs the jobs, then stop. Needs
    /// a tokio runtime; [`Scheduler::shutdown`] ends it. A second call
    /// replaces the first.
    pub fn retry_until_owner(self: &Arc<Self>, every: Duration) {
        let me = Arc::downgrade(self);
        let task = tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                let Some(sched) = me.upgrade() else {
                    return;
                };
                if sched.state().stopped {
                    return;
                }
                if sched.runs_jobs() {
                    return;
                }
                if let Err(e) = sched.boot() {
                    tracing::error!(target: LOG, "[scheduler] boot failed {e}");
                }
                if sched.runs_jobs() {
                    tracing::info!(target: LOG, "[scheduler] took the scheduler lock over");
                    return;
                }
                // Not asked (a preview server's `CLAUDIUS_SCHEDULER_DISABLED`).
                if sched.lock.state() != LockState::Elsewhere {
                    return;
                }
            }
        });
        if let Some(old) = lock(&self.retry).replace(task.abort_handle()) {
            old.abort();
        }
    }

    #[doc(hidden)]
    pub fn debug_state(&self) -> DebugState {
        let st = self.state();
        DebugState {
            timers: st
                .timers
                .iter()
                .map(|(k, t)| (k.clone(), t.due_ms, t.fired))
                .collect(),
            in_flight: st.in_flight.iter().cloned().collect(),
            live: st
                .live_runs
                .iter()
                .map(|(id, b)| LiveSnapshot {
                    run_id: id.clone(),
                    events: b.events.len(),
                    shared: b.events.iter().filter(|e| Arc::strong_count(e) > 1).count(),
                    done: b.done,
                    subscribers: b.subscribers.len(),
                    linger_until: b.linger_until,
                })
                .collect(),
            fires: self.fires.count.load(Ordering::SeqCst),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_delay_clamps_like_set_timeout() {
        assert_eq!(node_delay(0.0), 1.0);
        assert_eq!(node_delay(0.5), 1.0);
        assert_eq!(node_delay(1.0), 1.0);
        assert_eq!(node_delay(250.0), 250.0);
        assert_eq!(node_delay(NODE_TIMEOUT_MAX), NODE_TIMEOUT_MAX);
        assert_eq!(node_delay(NODE_TIMEOUT_MAX + 1.0), 1.0);
        assert_eq!(node_delay(f64::NAN), 1.0);
    }

    #[test]
    fn cron_text_is_what_cron_parser_parses() {
        assert_eq!(cron_text(None).as_deref(), Some(""));
        for falsy in [json!(null), json!(false), json!(0), json!("")] {
            assert_eq!(cron_text(Some(&falsy)).as_deref(), Some(""), "{falsy}");
        }
        assert_eq!(
            cron_text(Some(&json!("* * * * *"))).as_deref(),
            Some("* * * * *")
        );
        for thrown in [json!(5), json!(true), json!([]), json!({})] {
            assert_eq!(cron_text(Some(&thrown)), None, "{thrown}");
        }
    }

    #[test]
    fn keys_tell_ids_apart_like_a_map() {
        assert_eq!(key_of(&None), "undefined");
        assert_eq!(key_of(&Some(json!(null))), "null");
        assert_eq!(key_of(&Some(json!(5))), "5");
        assert_eq!(key_of(&Some(json!("5"))), "\"5\"");
    }

    #[test]
    fn the_env_switch_only_turns_it_off() {
        // G07d: on by default, so only an explicit no counts.
        for off in ["0", "false", "FALSE", " no ", "off", "\tOff\n"] {
            assert!(!enabled_by_env(Some(off)), "{off:?}");
        }
        for on in ["", "1", "true", "yes", "on", "2", " ", "nope", "false ish"] {
            assert!(enabled_by_env(Some(on)), "{on:?}");
        }
        assert!(enabled_by_env(None));
    }

    #[test]
    fn numbers_coerce_as_a_comparison_does() {
        assert!(to_number(None).is_nan());
        assert_eq!(to_number(Some(&json!(null))), 0.0);
        assert_eq!(to_number(Some(&json!(true))), 1.0);
        assert_eq!(to_number(Some(&json!(false))), 0.0);
        assert_eq!(to_number(Some(&json!(2.5))), 2.5);
        assert_eq!(to_number(Some(&json!(" 5 "))), 5.0);
        assert!(to_number(Some(&json!("x"))).is_nan());
        assert_eq!(to_number(Some(&json!([]))), 0.0);
        assert_eq!(to_number(Some(&json!([7]))), 7.0);
        assert!(to_number(Some(&json!([1, 2]))).is_nan());
        assert!(to_number(Some(&json!({}))).is_nan());
    }

    #[test]
    fn a_pid_is_alive_only_when_a_process_has_it() {
        assert!(pid_alive(f64::from(std::process::id())));
        // init: alive, and not ours (EPERM unless this runs as root).
        assert!(pid_alive(1.0));
        // Past any pid, and the values Node's range check refuses.
        for dead in [999_999.0, 1.5, f64::INFINITY, f64::NAN, -1e12] {
            assert!(!pid_alive(dead), "{dead}");
        }
    }

    #[test]
    fn a_result_counts() {
        let mut out = Outcome {
            transcript: Vec::new(),
            cost_usd: 0.0,
            input_tokens: 0.0,
            output_tokens: 0.0,
            status: "success",
            note: None,
            saw_result: false,
            last_tool_calls: LastToolCalls::default(),
        };
        out.count(&json!({"type": "assistant", "total_cost_usd": 9, "subtype": "x"}));
        assert_eq!((out.cost_usd, out.status), (0.0, "success"));
        assert!(!out.saw_result);
        out.count(
            &json!({"type": "result", "subtype": "success", "total_cost_usd": 0.1,
            "usage": {"input_tokens": 1, "output_tokens": 2}}),
        );
        out.count(&json!({"type": "result", "subtype": "", "total_cost_usd": 0.2, "usage": null}));
        assert_eq!(out.cost_usd, 0.1 + 0.2);
        assert_eq!((out.input_tokens, out.output_tokens), (1.0, 2.0));
        assert_eq!((out.status, out.note.clone()), ("success", None));
        out.count(&json!({"type": "result", "subtype": "error_max_turns", "total_cost_usd": "x"}));
        assert_eq!(out.cost_usd, 0.1 + 0.2);
        assert_eq!(
            (out.status, out.note),
            ("error", Some(json!("error_max_turns")))
        );
        assert!(out.saw_result);
    }

    /// A scheduler on a temp root and tokio's clock, with one enabled job
    /// `j` every 5 minutes and a CLI that can't launch.
    fn pinned() -> (tempfile::TempDir, Arc<Scheduler>, Value) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("schedule");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("jobs.json"),
            r#"{"jobs":[{"id":"j","cron":"*/5 * * * *","prompt":"p","enabled":true}]}"#,
        )
        .unwrap();
        let sched = Scheduler::new(SchedulerConfig {
            root,
            clock: Arc::new(TokioClock::new(1_793_106_120_000.0)),
            zone: Zone::Fixed(0),
            runner: RunnerOptions {
                claude_bin: Some(tmp.path().join("no-such-claude")),
                env: None,
            },
            ..Default::default()
        });
        let job = sched.store().get_job(&Some(json!("j"))).unwrap().unwrap();
        (tmp, sched, job)
    }

    #[tokio::test(start_paused = true)]
    async fn a_wake_from_a_replaced_timer_does_nothing() {
        // The timer woke as `arm` replaced it (its abort came too late):
        // the new timer isn't marked fired and the job doesn't fire.
        let (_tmp, sched, job) = pinned();
        sched.arm(&job).unwrap();
        let stale = sched.state().timers["\"j\""].seq;
        sched.arm(&job).unwrap();
        let due = sched.state().timers["\"j\""].due_ms;
        let now = sched.clock.now_ms();
        sched.on_timer("\"j\"", stale, Some(json!("j")), job, now);
        let st = sched.debug_state();
        assert_eq!(st.timers, vec![("\"j\"".to_owned(), due, false)]);
        assert_eq!(st.fires, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn disarming_ends_the_timer_task() {
        let (_tmp, sched, job) = pinned();
        let metrics = tokio::runtime::Handle::current().metrics();
        let before = metrics.num_alive_tasks();
        sched.arm(&job).unwrap();
        assert_eq!(metrics.num_alive_tasks(), before + 1);
        sched.disarm(&Some(json!("j")));
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert_eq!(metrics.num_alive_tasks(), before);
        assert!(sched.debug_state().timers.is_empty());
    }

    /// GF210: two quick changes whose timers are set in the other order.
    #[tokio::test(start_paused = true)]
    async fn the_timer_follows_the_stored_job_whatever_order_it_is_set_in() {
        let (_tmp, sched, _) = pinned();
        let id = Some(json!("j"));
        let patch = |k: &str, v: Value| {
            let patch: JobPatch = vec![(k.to_owned(), Some(v))];
            sched.store().patch_job(&id, &patch).unwrap();
        };
        let due = || sched.debug_state().timers.first().map(|t| t.1);
        // Disable, then enable; the disabling request sets its timer last.
        patch("enabled", json!(false));
        patch("enabled", json!(true));
        sched.sync_timer(&id).unwrap();
        let first = due();
        assert!(first.is_some());
        sched.sync_timer(&id).unwrap();
        assert_eq!(due(), first);
        // Two cron edits, likewise.
        patch("cron", json!("0 3 * * *"));
        patch("cron", json!("0 4 * * *"));
        sched.sync_timer(&id).unwrap();
        sched.sync_timer(&id).unwrap();
        let job = sched.store().get_job(&id).unwrap().unwrap();
        assert_eq!(job["nextRunAt"].as_f64(), due());
        assert_eq!(due().unwrap() % 86_400_000.0, 4.0 * 3_600_000.0);
        // Enable, then disable.
        patch("enabled", json!(false));
        sched.sync_timer(&id).unwrap();
        assert_eq!(due(), None);
    }

    #[test]
    fn outcome_classifies_is_error_and_needs_input() {
        // CC 2.1.337: subtype=success + is_error=true -> error with reason.
        let mut out = Outcome {
            transcript: Vec::new(),
            cost_usd: 0.0,
            input_tokens: 0.0,
            output_tokens: 0.0,
            status: "success",
            note: None,
            saw_result: false,
            last_tool_calls: LastToolCalls::default(),
        };
        out.count(&json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "permission_denials": [{"tool_name": "Bash", "auto_mode_unchecked": true}]
        }));
        assert_eq!(out.status, "error");
        assert_eq!(out.note, Some(json!("auto_mode_unchecked")));

        // CC 2.1.347: ended on denied AskUserQuestion -> needs_input (even with is_error: true).
        let mut q_out = Outcome {
            transcript: Vec::new(),
            cost_usd: 0.0,
            input_tokens: 0.0,
            output_tokens: 0.0,
            status: "success",
            note: None,
            saw_result: false,
            last_tool_calls: LastToolCalls::default(),
        };
        q_out.count(&json!({
            "type": "assistant",
            "message": {
                "id": "m1",
                "content": [{"type": "tool_use", "id": "tu-1", "name": "AskUserQuestion"}]
            }
        }));
        q_out.count(&json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "permission_denials": [{
                "tool_name": "AskUserQuestion",
                "tool_use_id": "tu-1",
                "tool_input": {"questions": [{"question": "Continue?"}]}
            }]
        }));
        assert_eq!(q_out.status, "needs_input");
        assert_eq!(
            q_out.note,
            Some(json!(
                "Claude stopped on a question nobody was there to answer: Continue?"
            ))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn failed_boot_retries_once_jobs_file_is_fixed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("schedule");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("jobs.json"), "{broken").unwrap();
        let sched = Scheduler::new(SchedulerConfig {
            root: root.clone(),
            clock: Arc::new(TokioClock::new(1_793_106_120_000.0)),
            zone: Zone::Fixed(0),
            ..Default::default()
        });
        assert!(sched.boot().unwrap_err().is_jobs_file_shape());

        // Fix jobs.json; boot must now succeed and arm the job without restart.
        std::fs::write(
            root.join("jobs.json"),
            r#"{"jobs":[{"id":"j","cron":"*/5 * * * *","prompt":"p","enabled":true}]}"#,
        )
        .unwrap();
        sched.boot().unwrap();
        assert_eq!(sched.debug_state().timers.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn losing_slot_claim_skips_silently_and_rearms_for_next_slot() {
        let (_tmp, sched, job) = pinned();
        let slot = 1_793_106_300_000.0;
        // Advance clock to the slot's fire time (3 minutes after pinned's base).
        tokio::time::advance(Duration::from_secs(180)).await;
        // Another process already claimed this slot.
        assert!(sched.store().claim_slot(&Some(json!("j")), slot));
        sched.fire(job, true, Some(slot)).await.unwrap();
        // No run was recorded.
        assert!(
            sched
                .store()
                .list_runs(&Some(json!("j")), 50.0)
                .unwrap()
                .is_empty()
        );
        // Re-armed for the next slot (5 minutes later).
        let stored = sched.store().get_job(&Some(json!("j"))).unwrap().unwrap();
        assert_eq!(stored["nextRunAt"].as_f64(), Some(slot + 300_000.0));
    }

    /// U14c1: a live process that isn't this one, to hold the lock.
    fn other_process() -> (std::process::Child, Holder) {
        let child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let started_at = crate::scheduler_lock::process_start_ms(pid).unwrap_or(0.0);
        let holder = Holder {
            pid: f64::from(pid),
            started_at,
            host: "other".into(),
        };
        (child, holder)
    }

    fn locked_store() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("schedule");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("jobs.json"),
            r#"{"jobs":[{"id":"j","cron":"*/5 * * * *","prompt":"p","enabled":true}]}"#,
        )
        .unwrap();
        (tmp, root)
    }

    fn locked_config(root: &std::path::Path) -> SchedulerConfig {
        SchedulerConfig {
            root: root.to_path_buf(),
            clock: Arc::new(TokioClock::new(1_793_106_120_000.0)),
            zone: Zone::Fixed(0),
            ..Default::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_lock_holder_arms_and_a_dead_holder_is_taken_over() {
        let (_tmp, root) = locked_store();
        let (mut kid, holder) = other_process();
        let theirs = Scheduler::with_lock_holder(locked_config(&root), holder.clone());
        let ours = Scheduler::new(locked_config(&root));
        assert!(!ours.runs_jobs(), "nothing is known before boot");

        theirs.boot().unwrap();
        assert!(theirs.runs_jobs());
        assert_eq!(theirs.debug_state().timers.len(), 1);
        ours.boot().unwrap();
        assert_eq!(ours.lock().state(), LockState::Elsewhere);
        assert!(!ours.runs_jobs());
        assert!(
            ours.debug_state().timers.is_empty(),
            "the second armed the jobs"
        );
        // The store still reads and writes for it.
        assert_eq!(ours.store().list_jobs().unwrap().len(), 1);

        // It asks again every 30 s; while the holder lives, it stays out.
        ours.retry_until_owner(Duration::from_secs(30));
        tokio::time::sleep(Duration::from_secs(95)).await;
        assert!(!ours.runs_jobs());
        assert_eq!(ours.lock().read_holder(), Some(holder));

        // The holder dies without releasing: the next try takes it over.
        kid.kill().unwrap();
        kid.wait().unwrap();
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert!(ours.runs_jobs());
        assert_eq!(ours.lock().state(), LockState::Held);
        assert_eq!(ours.debug_state().timers.len(), 1);
        assert_eq!(
            ours.lock().read_holder().as_ref(),
            Some(ours.lock().holder())
        );

        // Shutdown gives it up.
        ours.shutdown().await;
        assert!(!root.join(crate::scheduler_lock::LOCK_FILE).exists());
        assert!(!ours.runs_jobs());
    }

    #[tokio::test(start_paused = true)]
    async fn a_forced_scheduler_arms_whoever_holds_the_lock() {
        let (_tmp, root) = locked_store();
        let (mut kid, holder) = other_process();
        std::fs::write(
            root.join(crate::scheduler_lock::LOCK_FILE),
            holder.to_text(),
        )
        .unwrap();
        let ours = Scheduler::new(locked_config(&root));
        ours.set_forced(true);
        ours.boot().unwrap();
        assert_eq!(ours.lock().state(), LockState::Elsewhere);
        assert!(ours.runs_jobs());
        assert_eq!(ours.debug_state().timers.len(), 1);
        ours.shutdown().await;
        // Not ours to release.
        assert_eq!(ours.lock().read_holder(), Some(holder));
        kid.kill().unwrap();
        kid.wait().unwrap();
    }
}
