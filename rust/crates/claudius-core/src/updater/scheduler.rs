//! `lib/server/updater/scheduler.ts`: the background updater, one per
//! process ([`updater_scheduler`]).
//!
//! [`UpdaterScheduler::boot`] does nothing inside a customization preview
//! mirror or with `CLAUDIUS_UPDATER_DISABLED=1` (exactly `"1"`; the packaged
//! desktop app sets it, because there Electron owns updates). Otherwise it
//! ticks after 5 s, then every `intervalHours` (at least an hour). A tick checks (sharing a check in flight, see
//! [`detect::check_for_updates`]) and, in `cc-merge` / `ff-only` mode,
//! starts an apply when an update is waiting or the tree is stuck mid-update
//! (markers or unmerged entries the check can't see). A check that throws
//! re-arms at 24 h. `disabled` mode still re-arms, so a later settings change
//! is seen.
//!
//! Deliberate differences from the TS (GF405): a tick that starts an apply
//! re-arms too, so a failed or skipped one doesn't end the checks; the same
//! update isn't given to Claude every day after a merge that failed; and
//! `boot` keeps the `recovery` and `lastError` of an earlier process: that it
//! runs doesn't say that the update it was started from is built.
//!
//! Timers go through [`Timers`]; [`TokioTimers`] is the real one, with
//! Node's `setTimeout` clamp ([`node_delay_ms`]). It counts the time the
//! computer sleeps ([`wall_sleep`], GF825), as Node does on macOS. An apply
//! starts through a [`Launcher`] ([`apply::apply_update`] unless a test
//! swaps it). `main.rs` boots the scheduler with `--boot-tasks` (G12).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use futures::future::BoxFuture;

use crate::scheduler::{Clock, SystemClock, wall_sleep};
use crate::updater::apply::{self, ApplyOptions, ApplyOutcome, Phase, SharedApply};
use crate::updater::detect::{self, CheckResult};
use crate::updater::settings;
use crate::updater::unfinished::Unfinished;
use crate::updater::{git, restart, root};
use crate::{customize_runtime, log};

/// `BOOT_DELAY_MS`.
pub const BOOT_DELAY_MS: f64 = 5_000.0;
/// `HOUR_MS`.
pub const HOUR_MS: f64 = 3_600_000.0;
/// Node's `TIMEOUT_MAX` (2^31 - 1 ms, about 24.8 days).
pub const TIMEOUT_MAX: f64 = 2_147_483_647.0;

/// The delay Node's `setTimeout(fn, after)` really waits: anything outside
/// `1..=TIMEOUT_MAX` (NaN, or more than ~24.8 days) is 1 ms. So an
/// `intervalHours` above ~596.5 re-ticks at once, as in the TS.
pub fn node_delay_ms(after: f64) -> f64 {
    if (1.0..=TIMEOUT_MAX).contains(&after) {
        after
    } else {
        1.0
    }
}

/// What woke a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Boot,
    Daily,
    Manual,
}

/// `setTimeout` / `clearTimeout`.
pub trait Timers: Send + Sync {
    /// Run `fire` after `delay_ms` (the TS's requested delay; the real
    /// timer applies [`node_delay_ms`]). The answer is the timer's id.
    fn set(&self, delay_ms: f64, fire: BoxFuture<'static, ()>) -> u64;
    /// Cancel a timer that hasn't fired (one that has is a no-op).
    fn clear(&self, id: u64);
}

/// Timers on tokio, due by the wall clock too ([`wall_sleep`]).
pub struct TokioTimers {
    clock: Arc<dyn Clock>,
    next: AtomicU64,
    pending: Arc<Mutex<HashMap<u64, tokio::task::AbortHandle>>>,
}

impl Default for TokioTimers {
    fn default() -> TokioTimers {
        TokioTimers::with_clock(Arc::new(SystemClock))
    }
}

impl TokioTimers {
    pub fn with_clock(clock: Arc<dyn Clock>) -> TokioTimers {
        TokioTimers {
            clock,
            next: AtomicU64::new(0),
            pending: Arc::default(),
        }
    }
}

impl Timers for TokioTimers {
    fn set(&self, delay_ms: f64, fire: BoxFuture<'static, ()>) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let wait = Duration::from_secs_f64(node_delay_ms(delay_ms) / 1000.0);
        let pending = self.pending.clone();
        let elapsed = wall_sleep(self.clock.clone(), wait);
        // Held across the spawn, so the task can't forget itself first.
        let mut map = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let task = tokio::spawn(async move {
            elapsed.await;
            // Fired: a later `clear` of this id does nothing.
            pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            fire.await;
        });
        map.insert(id, task.abort_handle());
        id
    }

    fn clear(&self, id: u64) {
        if let Some(task) = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)
        {
            task.abort();
        }
    }
}

/// How a tick starts an apply (`applyUpdate()`).
pub type Launcher = Arc<dyn Fn(ApplyOptions) -> SharedApply + Send + Sync>;

/// `UpdaterScheduler`.
pub struct UpdaterScheduler {
    booted: AtomicBool,
    daily_timer: Mutex<Option<u64>>,
    timers: Arc<dyn Timers>,
    launch: Launcher,
    apply_options: Mutex<ApplyOptions>,
    /// The upstream commit whose merge failed last (see `launch_apply`).
    failed: Mutex<Option<String>>,
}

impl UpdaterScheduler {
    /// A scheduler whose ticks run [`apply::apply_update`].
    pub fn new(timers: Arc<dyn Timers>) -> Arc<UpdaterScheduler> {
        UpdaterScheduler::with_launcher(timers, Arc::new(apply::apply_update))
    }

    /// A scheduler whose ticks start applies through `launch`.
    pub fn with_launcher(timers: Arc<dyn Timers>, launch: Launcher) -> Arc<UpdaterScheduler> {
        Arc::new(UpdaterScheduler {
            booted: AtomicBool::new(false),
            daily_timer: Mutex::new(None),
            timers,
            launch,
            apply_options: Mutex::new(ApplyOptions::default()),
            failed: Mutex::new(None),
        })
    }

    /// The options an automatic apply runs with (its `claude`). It never
    /// sets `allowCcMerge`.
    pub fn set_apply_options(&self, opts: ApplyOptions) {
        *self
            .apply_options
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = ApplyOptions {
            allow_cc_merge: false,
            ..opts
        };
    }

    /// `boot()`, once per scheduler: see the module doc.
    pub fn boot(self: &Arc<Self>) {
        let disabled = std::env::var("CLAUDIUS_UPDATER_DISABLED").ok();
        self.boot_with(
            customize_runtime::is_running_inside_customization_mirror(),
            disabled.as_deref(),
        );
    }

    /// [`Self::boot`] with its two inputs: whether this process serves a
    /// customization mirror, and `$CLAUDIUS_UPDATER_DISABLED`.
    pub fn boot_with(self: &Arc<Self>, inside_mirror: bool, disabled_env: Option<&str>) {
        if self.booted.swap(true, Ordering::SeqCst) {
            return;
        }
        if inside_mirror || disabled_env == Some("1") {
            return;
        }
        let me = self.clone();
        self.timers.set(
            BOOT_DELAY_MS,
            Box::pin(async move { me.tick(Source::Boot).await }),
        );
    }

    /// `runNow()`: a manual tick, done when its check is (an apply it
    /// starts runs on).
    pub async fn run_now(self: &Arc<Self>) {
        self.tick(Source::Manual).await;
    }

    /// `tick(source)`.
    pub async fn tick(self: &Arc<Self>, source: Source) {
        // CC 2.1.335: a file that can't be read is no settings at all (not
        // the defaults, whose `cc-merge` would auto-apply): retry later.
        let settings = match settings::get_updater_settings() {
            Ok(settings) => settings,
            Err(e) => {
                tracing::warn!(target: log::API, "[updater] tick failed: {}", e.message);
                self.schedule_next(24.0);
                return;
            }
        };
        if settings.mode == "disabled" {
            self.schedule_next(settings.interval_hours);
            return;
        }
        let result = match detect::check_for_updates().await {
            Ok(result) => result,
            Err(e) => {
                tracing::warn!(target: log::API, "[updater] tick failed: {e}");
                self.schedule_next(24.0);
                return;
            }
        };
        let auto_apply = settings.mode == "cc-merge" || settings.mode == "ff-only";
        let available = match &result {
            CheckResult::UpdateAvailable { pending } => Some(pending["remoteSha"].to_string()),
            _ => None,
        };
        // Stuck mid-update: HEAD is at upstream, so the check says
        // up to date while the tree can't be built.
        let root = root::install_root();
        // So does one that only waits for its restart (GF406).
        let waits =
            Unfinished::load(&root).is_some_and(|u| u.detail.ends_with(restart::WOULD_STOP));
        let stuck = auto_apply && available.is_none() && (waits || git::has_conflicts(&root).await);
        let mut next = settings.interval_hours;
        if auto_apply && (available.is_some() || stuck) {
            let what = available.unwrap_or_default();
            let failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
            let again = failed.as_ref() == Some(&what);
            drop(failed);
            if !again || source == Source::Manual {
                self.launch_apply(what);
            }
            // Past Node's limit it would be a tick each millisecond.
            next = next.min(TIMEOUT_MAX / HOUR_MS);
        }
        self.schedule_next(next);
    }

    /// `void applyUpdate().catch(…)`, for the upstream commit `what` (empty: a
    /// stuck tree).
    fn launch_apply(self: &Arc<Self>, what: String) {
        let opts = self
            .apply_options
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let run = (self.launch)(opts);
        let me = self.clone();
        tokio::spawn(async move {
            let done = run.await;
            if let Err(e) = &done {
                tracing::warn!(target: log::API, "[updater] apply failed: {e}");
            }
            // Chats at work: sooner than the next day.
            if let Ok(
                ApplyOutcome::Skipped { reason }
                | ApplyOutcome::Error {
                    message: reason, ..
                },
            ) = &done
                && reason.ends_with(restart::WOULD_STOP)
            {
                me.schedule_next(1.0);
            }
            // The user has to look at these; anything else may work next time.
            let failed = matches!(
                done,
                Ok(ApplyOutcome::Conflicts { .. }
                    | ApplyOutcome::Error {
                        phase: Phase::Merge,
                        ..
                    })
            );
            *me.failed.lock().unwrap_or_else(PoisonError::into_inner) = failed.then_some(what);
        });
    }

    /// `scheduleNext(intervalHours)`: the daily timer, re-armed.
    fn schedule_next(self: &Arc<Self>, interval_hours: f64) {
        let mut daily = self
            .daily_timer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(id) = daily.take() {
            self.timers.clear(id);
        }
        let delay = HOUR_MS.max(interval_hours * HOUR_MS);
        let me = self.clone();
        *daily = Some(
            self.timers
                .set(delay, Box::pin(async move { me.tick(Source::Daily).await })),
        );
    }
}

static SCHEDULER: LazyLock<Arc<UpdaterScheduler>> =
    LazyLock::new(|| UpdaterScheduler::new(Arc::new(TokioTimers::default())));

/// The process's scheduler (`updaterScheduler`).
pub fn updater_scheduler() -> &'static Arc<UpdaterScheduler> {
    &SCHEDULER
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::TokioClock;

    #[test]
    fn node_clamps_out_of_range_delays_to_one_ms() {
        assert_eq!(node_delay_ms(5_000.0), 5_000.0);
        assert_eq!(node_delay_ms(1.0), 1.0);
        assert_eq!(node_delay_ms(TIMEOUT_MAX), TIMEOUT_MAX);
        assert_eq!(node_delay_ms(TIMEOUT_MAX + 1.0), 1.0);
        assert_eq!(node_delay_ms(600.0 * HOUR_MS), 1.0);
        assert_eq!(node_delay_ms(f64::INFINITY), 1.0);
        assert_eq!(node_delay_ms(f64::NAN), 1.0);
        assert_eq!(node_delay_ms(0.5), 1.0);
        assert_eq!(node_delay_ms(0.0), 1.0);
    }

    #[tokio::test]
    async fn tokio_timers_fire_once_and_clear_before_firing() {
        let timers = TokioTimers::default();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let t1 = tx.clone();
        let a = timers.set(1.0, Box::pin(async move { t1.send("a").unwrap() }));
        let t2 = tx.clone();
        let b = timers.set(30.0, Box::pin(async move { t2.send("b").unwrap() }));
        assert_ne!(a, b);
        timers.clear(b);
        assert_eq!(rx.recv().await, Some("a"));
        // `a` fired: clearing it now is a no-op.
        timers.clear(a);
        drop(tx);
        assert_eq!(rx.recv().await, None);
    }

    #[tokio::test]
    async fn an_out_of_range_delay_fires_after_one_ms_like_node() {
        let timers = TokioTimers::default();
        let (tx, rx) = tokio::sync::oneshot::channel();
        timers.set(
            600.0 * HOUR_MS,
            Box::pin(async move { tx.send(()).unwrap() }),
        );
        tokio::time::timeout(Duration::from_secs(10), rx)
            .await
            .expect("a 600 h delay waits 1 ms")
            .unwrap();
    }

    /// GF825: `set` a day's timer, then move the wall clock alone by
    /// `jump_ms`; how long tokio's clock runs until it fires.
    async fn a_day_with_a_jump(jump_ms: i64) -> Duration {
        let clock = Arc::new(TokioClock::new(1_793_106_120_000.0));
        let timers = TokioTimers::with_clock(clock.clone());
        let (tx, rx) = tokio::sync::oneshot::channel();
        timers.set(
            24.0 * HOUR_MS,
            Box::pin(async move { tx.send(()).unwrap() }),
        );
        let start = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_secs(3600)).await;
        clock.jump(jump_ms);
        rx.await.unwrap();
        start.elapsed()
    }

    #[tokio::test(start_paused = true)]
    async fn the_daily_timer_counts_the_time_asleep() {
        let hour = HOUR_MS as i64;
        let near = |got: Duration, want_s: u64| {
            let late = got.as_secs_f64() - want_s as f64;
            assert!((0.0..=30.1).contains(&late), "{got:?}, not {want_s} s");
        };
        near(a_day_with_a_jump(0).await, 24 * 3600);
        // Ten hours of sleep; then more than the day.
        near(a_day_with_a_jump(10 * hour).await, 14 * 3600);
        near(a_day_with_a_jump(40 * hour).await, 3600);
        // A clock set back doesn't hold it up.
        near(a_day_with_a_jump(-48 * hour).await, 24 * 3600);
    }
}
