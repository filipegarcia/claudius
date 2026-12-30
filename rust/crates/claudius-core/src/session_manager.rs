//! Process-wide registry of live sessions — port of
//! `lib/server/session-manager.ts` + `lib/server/session-resume.ts`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::permission_mode_record::{
    PersistedMode, TranscriptMode, pick_recorded_permission_mode, read_permission_mode_record,
};
use crate::session::{RuntimeOptions, SendOptions, Session, SessionError, SessionOptions};
use crate::session_locks::{self, LockIdentity, SessionOwnedError, SessionOwner};
use crate::{log, paths, sessions_store, workspaces};

const DEFAULT_IDLE_REAP_MS: u64 = 60 * 60 * 1000;

/// `CLAUDIUS_SESSION_IDLE_REAP_MS` (min 5 s, default 1 h).
pub fn reap_ms() -> u64 {
    reap_ms_from(
        std::env::var("CLAUDIUS_SESSION_IDLE_REAP_MS")
            .ok()
            .as_deref(),
    )
}

/// `reapMs()` on the variable's value, as `setTimeout` takes it: `Number(raw)`
/// (so `0x1388` and a BOM-led `6000` count, a NEL-led one doesn't), at least
/// 5 s, else 1 h; past `2^31 - 1` ms node fires after 1 ms.
pub fn reap_ms_from(raw: Option<&str>) -> u64 {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return DEFAULT_IDLE_REAP_MS;
    };
    let n = claudius_agent::js::to_number(raw);
    if !n.is_finite() || n < 5_000.0 {
        return DEFAULT_IDLE_REAP_MS;
    }
    if n > f64::from(i32::MAX) { 1 } else { n as u64 }
}

/// A start in flight; it fails with what `start()` threw (`name`, `message`).
type Starting = watch::Receiver<Option<Result<Arc<Session>, (&'static str, String)>>>;

/// A dead-CLI rebuild in flight, so concurrent callers share one
/// ([`SessionManager::restart_if_dead`]).
type Restarting = watch::Receiver<Option<Result<(Arc<Session>, bool), DeadReason>>>;

#[derive(Default)]
struct Inner {
    /// In the order they were registered (a JS `Map`).
    sessions: indexmap::IndexMap<String, Arc<Session>>,
    starting: HashMap<String, Starting>,
    reap_timers: HashMap<String, JoinHandle<()>>,
    watchers: HashMap<String, JoinHandle<()>>,
    /// `thinkingRecoveryAttempts`: consecutive thinking-replay rebuilds per
    /// id, kept across the rebuilds and cleared by a successful turn.
    thinking_recovery_attempts: HashMap<String, u32>,
    /// `thinkingRecoveryDropped` (CC 2.1.349): the tool calls dropped by
    /// those rebuilds, without duplicates. Each rewind also cuts the previous
    /// attempt and the reminder on its prompt, so attempt 3 would otherwise
    /// not hear about attempt 1's edits. Cleared with the count.
    thinking_recovery_dropped: HashMap<String, indexmap::IndexSet<String>>,
    /// `deadRestartAttempts`: consecutive dead-CLI restarts per id and when
    /// the last one was tried, cleared by a successful turn and refilled
    /// after [`DEAD_RESTART_COOLDOWN_MS`].
    dead_restart_attempts: HashMap<String, (u32, i64)>,
    restarting: HashMap<String, Restarting>,
    /// U23a: the every-5 s re-check of this manager's session locks, armed
    /// with the first registered session.
    claim_timer: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub struct SessionManager {
    inner: Mutex<Inner>,
    /// Defaults merged into every new session (claude binary, env).
    pub runtime: Mutex<RuntimeOptions>,
    /// The idle reap window in ms, in place of [`reap_ms`] (tests; no 5 s
    /// floor).
    pub reap_ms_override: Mutex<Option<u64>>,
    /// `Date.now()` as the dead-restart budget reads it (tests pin it; the
    /// wall clock otherwise).
    #[allow(clippy::type_complexity)]
    pub dead_restart_clock: Mutex<Option<Arc<dyn Fn() -> i64 + Send + Sync>>>,
    /// Override for [`REWIND_ROUTE_TIMEOUT_MS`] (tests).
    pub rewind_timeout_ms_override: Mutex<Option<u64>>,
    /// U23a: who this manager's session locks name, in place of this process
    /// ([`session_locks::self_identity`]); tests give two managers on one
    /// HOME their own.
    pub lock_identity: Mutex<Option<LockIdentity>>,
}

pub fn session_manager() -> &'static Arc<SessionManager> {
    static M: OnceLock<Arc<SessionManager>> = OnceLock::new();
    M.get_or_init(|| Arc::new(SessionManager::default()))
}

/// `recoverInPlace`'s cap on consecutive rebuilds.
pub const MAX_THINKING_RECOVERY_ATTEMPTS: u32 = 3;

/// `MAX_DEAD_RESTARTS`: consecutive dead-CLI restarts allowed without a
/// successful turn.
pub const MAX_DEAD_RESTARTS: u32 = 3;

/// `DEAD_RESTART_COOLDOWN_MS`: the dead-restart budget refills after this
/// long without an attempt, so a session whose boot failure the user has
/// since fixed can be restarted again without closing every tab first.
pub const DEAD_RESTART_COOLDOWN_MS: i64 = 5 * 60_000;

/// `REWIND_ROUTE_TIMEOUT_MS` (CC 2.1.332): how long `POST /:id/rewind` waits
/// for `rewind_files` before returning 504.
pub const REWIND_ROUTE_TIMEOUT_MS: u64 = 20_000;

/// `rewindTimeoutMessage(dryRun)` (CC 2.1.332).
pub fn rewind_timeout_message(dry_run: bool) -> &'static str {
    if dry_run {
        "Claude's process isn't responding, so the code changes couldn't be checked. Try again once it has started."
    } else {
        "Claude's process isn't responding. The restore may still be applied once it answers, so check your files before trying again."
    }
}

/// Why [`SessionManager::restart_if_dead`] couldn't hand back a live
/// session (`RestartIfDeadResult`'s `reason`).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeadReason {
    /// The id isn't live.
    #[error("gone")]
    Gone,
    /// The budget is used up (no successful turn since).
    #[error("max_attempts")]
    MaxAttempts,
    /// A passive caller's restart wasn't taken: the budget is already in use,
    /// or the CLI never came up ([`Session::came_up_live`]).
    #[error("skipped")]
    Skipped,
    /// The rebuild's `create` threw; the dead session stays bound.
    #[error("failed: {0}")]
    Failed(String),
}

/// What [`SessionManager::restart_if_dead`] hands back: the live session, and
/// whether it had to be rebuilt (TS `{ok: true, session, restarted}`).
#[derive(Clone)]
pub struct Restarted {
    pub session: Arc<Session>,
    pub restarted: bool,
}

/// `deadSessionResponse(res)`: the `{error}` body and status a route answers
/// when `restart_if_dead` couldn't hand back a live session, so the input,
/// queue (and TS's loop-cancel) routes all report a dead CLI the same way
/// instead of answering `ok` for a message that went nowhere.
pub fn dead_session_response(reason: &DeadReason) -> (String, u16) {
    match reason {
        DeadReason::Gone => ("session not found".to_owned(), 404),
        DeadReason::MaxAttempts => (
            "This session's process keeps exiting, so it wasn't restarted again. Check the error in the chat, or start a new session.".to_owned(),
            503,
        ),
        // `res.error ?? "unknown error"`: a skipped restart carries none.
        DeadReason::Failed(e) => (format!("Couldn't restart the session: {e}"), 503),
        DeadReason::Skipped => ("Couldn't restart the session: unknown error".to_owned(), 503),
    }
}

/// Why `recover_in_place` / `restart_in_place` didn't rebuild.
#[derive(Debug, thiserror::Error)]
pub enum RecoverError {
    /// The id isn't live (`reason: "gone"`).
    #[error("gone")]
    Gone,
    /// The cap was reached without a successful turn (`"max_attempts"`).
    #[error("max_attempts")]
    MaxAttempts,
    /// The rebuild's `create` failed (a TS throw).
    #[error(transparent)]
    Create(#[from] CreateError),
}

#[derive(Debug, thiserror::Error)]
pub enum CreateError {
    #[error(transparent)]
    Invalid(#[from] SessionError),
    #[error("{0}")]
    Start(String),
    /// `start()` threw: the JS error's `name` and `message`.
    #[error("{message}")]
    Threw { name: &'static str, message: String },
    /// U23a: another live Claudius process owns the session (its lock), and
    /// the create didn't take over. The create route's 409.
    #[error(transparent)]
    Owned(#[from] SessionOwnedError),
}

impl CreateError {
    /// The thrown error's `name`, as the create route reports it.
    pub fn name(&self) -> &'static str {
        match self {
            CreateError::Threw { name, .. } => name,
            CreateError::Owned(_) => "SessionOwnedError",
            _ => "Error",
        }
    }
}

impl SessionManager {
    /// `create(opts)` — dedupes a resume against live and in-flight starts.
    pub async fn create(
        self: &Arc<Self>,
        opts: SessionOptions,
    ) -> Result<Arc<Session>, CreateError> {
        self.create_with(opts, false).await
    }

    /// U23a: who this manager's locks name.
    fn lock_identity(&self) -> LockIdentity {
        self.lock_identity
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(session_locks::self_identity)
    }

    /// `create({ ...opts, takeover })`: U23a's `takeover` resumes a session
    /// another Claudius process owns (its "Take over"); without it that
    /// resume fails with [`CreateError::Owned`]. Never part of
    /// [`SessionOptions`], so a rebuild can't carry it.
    pub async fn create_with(
        self: &Arc<Self>,
        mut opts: SessionOptions,
        takeover: bool,
    ) -> Result<Arc<Session>, CreateError> {
        if let Some(resume) = opts.resume.clone() {
            let in_flight = {
                let inner = self.inner.lock().unwrap();
                if let Some(s) = inner.sessions.get(&resume) {
                    let s = s.clone();
                    drop(inner);
                    self.cancel_reap(&resume);
                    return Ok(s);
                }
                inner.starting.get(&resume).cloned()
            };
            if let Some(mut rx) = in_flight {
                let res = rx
                    .wait_for(Option::is_some)
                    .await
                    .map_err(|e| CreateError::Start(e.to_string()))?;
                return res
                    .clone()
                    .unwrap()
                    .map_err(|(name, message)| CreateError::Threw { name, message });
            }
        }
        if opts.runtime.claude_bin.is_none() && opts.runtime.env_override.is_none() {
            opts.runtime = self.runtime.lock().unwrap().clone();
        }
        let session = Session::new(opts)?;
        session.attach_manager(Arc::downgrade(self));
        let id = session.id.clone();
        // U23a: own the session before its CLI spawns: a second `--resume`
        // of a transcript another process is writing would append to it.
        let me = self.lock_identity();
        session_locks::acquire_session_lock(&id, takeover, &me)?;
        let (tx, rx) = watch::channel(None);
        self.inner.lock().unwrap().starting.insert(id.clone(), rx);

        session.start().await;
        // `start()` threw: end what it set up and fail the create, and every
        // create waiting on it.
        if let Some((name, message)) = session.take_start_error() {
            self.inner.lock().unwrap().starting.remove(&id);
            let _ = tx.send(Some(Err((name, message.clone()))));
            session.end().await;
            session_locks::release_session_lock(&id, &me);
            return Err(CreateError::Threw { name, message });
        }
        self.inner.lock().unwrap().starting.remove(&id);
        self.register(session.clone());
        let _ = tx.send(Some(Ok(session.clone())));
        Ok(session)
    }

    /// `register(session)`: publish a started session and wire its idle
    /// reaping. Shared by `create` and the failed-rebuild path of
    /// [`Self::restart_if_dead`], which puts the dead session back.
    fn register(self: &Arc<Self>, session: Arc<Session>) {
        let id = session.id.clone();
        self.inner
            .lock()
            .unwrap()
            .sessions
            .insert(id.clone(), session.clone());
        // onSubscriberCountChange → (re)arm or cancel the idle reaper.
        let mut counts = session.subscriber_count_watch();
        let me = Arc::downgrade(self);
        let wid = id.clone();
        let watcher = tokio::spawn(async move {
            while counts.changed().await.is_ok() {
                let n = *counts.borrow();
                let Some(m) = me.upgrade() else { break };
                if n > 0 {
                    m.cancel_reap(&wid);
                } else {
                    m.schedule_reap(&wid);
                }
            }
        });
        if let Some(old) = self
            .inner
            .lock()
            .unwrap()
            .watchers
            .insert(id.clone(), watcher)
        {
            old.abort();
        }
        self.schedule_reap(&id);
        self.arm_claim_timer();
    }

    /// U23a: re-read a live session's lock. `None` while this process still
    /// owns it. When another process has taken it over, the session
    /// announces `claim_lost` to its tabs and is closed (its CLI with it),
    /// and the new owner comes back. Runs before each send and every
    /// [`session_locks::CLAIM_CHECK_MS`].
    pub fn check_claim(self: &Arc<Self>, session: &Session) -> Option<SessionOwner> {
        if let Some(lost) = session.lost_claim() {
            return Some(lost);
        }
        let registered = self
            .get(&session.id)
            .is_some_and(|s| std::ptr::eq(Arc::as_ptr(&s), session));
        if !registered {
            return None;
        }
        let owner = session_locks::check_session_lock(&session.id, &self.lock_identity())?;
        session.announce_claim_lost(&owner);
        let me = self.clone();
        let id = session.id.clone();
        tokio::spawn(async move { me.remove(&id).await });
        Some(owner)
    }

    fn arm_claim_timer(self: &Arc<Self>) {
        let mut inner = self.inner.lock().unwrap();
        if inner.claim_timer.is_some() {
            return;
        }
        let me = Arc::downgrade(self);
        inner.claim_timer = Some(tokio::spawn(async move {
            let every = Duration::from_millis(session_locks::CLAIM_CHECK_MS);
            loop {
                tokio::time::sleep(every).await;
                let Some(m) = me.upgrade() else { return };
                for s in m.list() {
                    m.check_claim(&s);
                }
                let mut inner = m.inner.lock().unwrap();
                if inner.sessions.is_empty() {
                    inner.claim_timer = None;
                    return;
                }
            }
        }));
    }

    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.inner.lock().unwrap().sessions.get(id).cloned()
    }

    /// `[...this.sessions.values()]`: registration order (a failed rebuild
    /// puts its dead session back last).
    pub fn list(&self) -> Vec<Arc<Session>> {
        self.inner
            .lock()
            .unwrap()
            .sessions
            .values()
            .cloned()
            .collect()
    }

    pub fn sessions_by_cwd(&self, cwd: &str) -> Vec<Arc<Session>> {
        self.list().into_iter().filter(|s| s.cwd == cwd).collect()
    }

    pub async fn remove(&self, id: &str) {
        let Some(session) = self.get(id) else { return };
        self.cancel_reap(id);
        if let Some(w) = self.inner.lock().unwrap().watchers.remove(id) {
            w.abort();
        }
        session.end().await;
        self.inner.lock().unwrap().sessions.shift_remove(id);
        // U23a: a lock another process took over stays theirs.
        session_locks::release_session_lock(id, &self.lock_identity());
    }

    /// `recoverInPlace(id, { resumeAt, replayPrompt, droppedToolUses })`: rebuild a
    /// session wedged by the thinking-block replay 400 under the same id (so
    /// open tabs keep their URL and reconnect), resumed at `resume_at` so the
    /// poisoned turn is dropped, then re-send `replay_prompt` (with a next-turn
    /// reminder listing the tool calls dropped by this and the previous
    /// attempts in a row, if any, CC 2.1.349).
    /// Capped at [`MAX_THINKING_RECOVERY_ATTEMPTS`] in a row, so a turn that
    /// re-poisons on replay surfaces instead of looping.
    pub async fn recover_in_place(
        self: &Arc<Self>,
        id: &str,
        resume_at: &str,
        replay_prompt: &str,
        dropped_tool_uses: &[String],
    ) -> Result<(), RecoverError> {
        let Some(carry) = self.get(id).map(|s| s.rebuild_options()) else {
            return Err(RecoverError::Gone);
        };
        let dropped: Vec<String> = {
            let mut inner = self.inner.lock().unwrap();
            let attempts = inner
                .thinking_recovery_attempts
                .entry(id.to_owned())
                .or_default();
            if *attempts >= MAX_THINKING_RECOVERY_ATTEMPTS {
                return Err(RecoverError::MaxAttempts);
            }
            *attempts += 1;
            let dropped = inner
                .thinking_recovery_dropped
                .entry(id.to_owned())
                .or_default();
            dropped.extend(dropped_tool_uses.iter().cloned());
            dropped.iter().cloned().collect()
        };
        self.remove(id).await;
        let session = self
            .create(SessionOptions {
                resume: Some(id.to_owned()),
                resume_session_at: Some(resume_at.to_owned()),
                ..carry
            })
            .await?;
        // CC 2.1.349: queue the "may have run already" note on the NEW instance
        // before re-sending the prompt so send_input drains it onto the queued
        // content only (never the visible echo).
        if let Some(body) = crate::thinking_replay::build_replayed_turn_reminder(&dropped) {
            session.queue_reminder(&body);
        }
        session.send_input(replay_prompt, &[], SendOptions::default());
        Ok(())
    }

    /// `restartInPlace(id)`: the account switch's rebuild under the same id,
    /// resumed from the whole transcript with nothing re-sent and no cap.
    pub async fn restart_in_place(self: &Arc<Self>, id: &str) -> Result<(), RecoverError> {
        let Some(carry) = self.get(id).map(|s| s.rebuild_options()) else {
            return Err(RecoverError::Gone);
        };
        self.remove(id).await;
        self.create(SessionOptions {
            resume: Some(id.to_owned()),
            ..carry
        })
        .await?;
        Ok(())
    }

    /// `noteThinkingRecoverySuccess(id)`: a clean turn (no `is_error`) clears
    /// the consecutive-recovery count and the tool calls those attempts
    /// dropped.
    pub fn note_thinking_recovery_success(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.thinking_recovery_attempts.remove(id);
        inner.thinking_recovery_dropped.remove(id);
        // A turn completed, so the CLI is healthy again: the dead-restart
        // budget goes too (CC 2.1.311).
        inner.dead_restart_attempts.remove(id);
    }

    /// `Date.now()` as the dead-restart budget reads it.
    fn dead_now(&self) -> i64 {
        match self.dead_restart_clock.lock().unwrap().as_ref() {
            Some(f) => f(),
            None => crate::now_ms(),
        }
    }

    /// `restartIfDead(id, {passive})` (CC 2.1.311): when a session's CLI ends
    /// on its own ([`Session::is_dead`]) the session stays bound with `done`
    /// set and `send_input` silently drops every message. This rebuilds it
    /// under the SAME id, resumed from its own transcript, then closes the old
    /// instance's streams so open tabs reconnect to the new one (the new
    /// `start()` drains whatever is left in the persisted queue).
    ///
    /// A live session comes back unchanged, an unknown id is
    /// [`DeadReason::Gone`], and concurrent callers share one rebuild. Capped
    /// at [`MAX_DEAD_RESTARTS`] in a row without a successful turn, so a CLI
    /// that dies on boot surfaces instead of respawning on every send; the
    /// budget refills after [`DEAD_RESTART_COOLDOWN_MS`] without an attempt.
    /// A failed rebuild leaves the dead session bound (and its streams open),
    /// so read-only routes keep working and the write routes report it.
    ///
    /// `passive` callers (a stream connect, a poller — not a user action) get
    /// only the first attempt, and only for a session that came up live:
    /// otherwise [`DeadReason::Skipped`], and they keep the dead instance
    /// read-only.
    ///
    /// Write routes call this unconditionally rather than gating on
    /// `get(id)`: the id is briefly unbound while a rebuild runs, and only
    /// this joins the one in flight.
    pub async fn restart_if_dead(
        self: &Arc<Self>,
        id: &str,
        passive: bool,
    ) -> Result<Restarted, DeadReason> {
        let in_flight = self.inner.lock().unwrap().restarting.get(id).cloned();
        if let Some(mut rx) = in_flight {
            return match rx.wait_for(Option::is_some).await {
                // The rebuild's task panicked before it could report.
                Err(e) => Err(DeadReason::Failed(e.to_string())),
                Ok(res) => res
                    .clone()
                    .unwrap()
                    .map(|(session, restarted)| Restarted { session, restarted }),
            };
        }
        let Some(existing) = self.get(id) else {
            return Err(DeadReason::Gone);
        };
        if !existing.is_dead() {
            return Ok(Restarted {
                session: existing,
                restarted: false,
            });
        }
        let now = self.dead_now();
        let (tx, rx) = watch::channel(None);
        {
            let mut inner = self.inner.lock().unwrap();
            let attempts = match inner.dead_restart_attempts.get(id) {
                Some((count, at)) if now - at < DEAD_RESTART_COOLDOWN_MS => *count,
                _ => 0,
            };
            if passive && (attempts > 0 || !existing.came_up_live()) {
                return Err(DeadReason::Skipped);
            }
            if attempts >= MAX_DEAD_RESTARTS {
                return Err(DeadReason::MaxAttempts);
            }
            inner
                .dead_restart_attempts
                .insert(id.to_owned(), (attempts + 1, now));
            inner.restarting.insert(id.to_owned(), rx);
        }
        // The rebuild runs as its own task, as TS's promise runs to the end
        // whoever awaits it: a send whose request is dropped mid-rebuild (a
        // closed tab) must not leave the id unbound and `restarting` stuck
        // for every later caller.
        let me = self.clone();
        let owned = id.to_owned();
        let rebuild = tokio::spawn(async move {
            let id = owned.as_str();
            let carry = existing.rebuild_options();
            me.remove(id).await;
            let res = match me
                .create(SessionOptions {
                    resume: Some(id.to_owned()),
                    ..carry
                })
                .await
            {
                // The old instance is finished: let its tabs reconnect and
                // bind to the new session.
                Ok(session) => {
                    existing.close_streams();
                    Ok((session, true))
                }
                Err(e) => {
                    // The rebuild failed (a CLI that dies on boot, an
                    // unreadable settings.json). Keep the dead instance
                    // bound: `remove` dropped it, but read-only routes and its
                    // still-attached streams need something to talk to, and
                    // the write routes report the failure. Its streams stay
                    // open, because closing them would only reconnect into
                    // another doomed restart.
                    let message = e.to_string();
                    if me.get(id).is_none() {
                        me.register(existing);
                    }
                    Err(DeadReason::Failed(message))
                }
            };
            let _ = tx.send(Some(res.clone()));
            me.inner.lock().unwrap().restarting.remove(id);
            res
        });
        match rebuild.await {
            Ok(res) => res.map(|(session, restarted)| Restarted { session, restarted }),
            // A panic in the rebuild: don't leave later callers joining it.
            Err(e) => {
                self.inner.lock().unwrap().restarting.remove(id);
                Err(DeadReason::Failed(e.to_string()))
            }
        }
    }

    fn schedule_reap(self: &Arc<Self>, id: &str) {
        self.cancel_reap(id);
        let me = Arc::downgrade(self);
        let rid = id.to_owned();
        let window = self
            .reap_ms_override
            .lock()
            .unwrap()
            .unwrap_or_else(reap_ms);
        let t = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(window)).await;
            let Some(m) = me.upgrade() else { return };
            m.inner.lock().unwrap().reap_timers.remove(&rid);
            let Some(s) = m.get(&rid) else { return };
            if s.subscriber_count() > 0 {
                return;
            }
            if s.has_pending_user_prompts() {
                m.schedule_reap(&rid);
                return;
            }
            // Likewise an armed `/loop` wake-up or session cron: its timer
            // lives in the CLI, so reaping would silently stop the loop
            // (CC 2.1.292). Re-checked every window.
            if s.has_armed_loops(crate::now_ms()) {
                m.schedule_reap(&rid);
                return;
            }
            // And a background agent, workflow or teammate still running in
            // the CLI: `/clear` leaves its session with no subscribers, and
            // reaping would kill it (CC 2.1.319). Shells don't count, and a
            // hung agent stops counting after a long silence.
            if s.has_live_background_agents() {
                m.schedule_reap(&rid);
                return;
            }
            m.remove(&rid).await;
        });
        self.inner
            .lock()
            .unwrap()
            .reap_timers
            .insert(id.to_owned(), t);
    }

    fn cancel_reap(&self, id: &str) {
        if let Some(t) = self.inner.lock().unwrap().reap_timers.remove(id) {
            t.abort();
        }
    }

    /// `getOrResumeSession(id)`.
    pub async fn get_or_resume(self: &Arc<Self>, id: &str) -> Option<Arc<Session>> {
        if let Some(s) = self.get(id) {
            tracing::debug!(target: log::SESS_LOAD, id, "[sess-load] getOrResumeSession in-memory hit");
            // CC 2.1.311 — a session whose CLI died between turns is restarted
            // while a tab is attached (a stream connect, a poller). Passive:
            // only the first attempt, and only once the CLI had come up, so a
            // poll can't use up the budget meant for the user's next send or
            // respawn a CLI that dies on boot. When it can't restart, the dead
            // instance still comes back, so read-only routes keep working and
            // the write routes report the failure.
            if s.is_dead() {
                return match self.restart_if_dead(id, true).await {
                    Ok(r) => Some(r.session),
                    Err(_) => Some(s),
                };
            }
            return Some(s);
        }
        let info = sessions_store::info(id, None);
        let file_info_found = info.is_some();
        let Some(cwd) = info.and_then(|i| i.cwd).filter(|c| !c.is_empty()) else {
            tracing::debug!(
                target: log::SESS_LOAD,
                id,
                fileInfoFound = file_info_found,
                "[sess-load] getOrResumeSession: no fileInfo/cwd — returning null"
            );
            return None;
        };
        tracing::debug!(target: log::SESS_LOAD, id, cwd = %cwd, "[sess-load] getOrResumeSession: resuming from disk");
        let all = workspaces::list().unwrap_or_default();
        let origin = all.iter().find(|w| w.root_path == cwd);
        let default_mode = origin
            .and_then(|w| w.default_str("permissionMode"))
            .map(str::to_owned);
        let model = origin
            .and_then(|w| w.default_str("model"))
            .map(str::to_owned);
        let default_agent = origin.and_then(|w| w.default_str("agent"));
        let permission_mode = self.resume_permission_mode(id, &cwd, default_mode);
        // CC 2.1.334 parity — a reaped `/fork` keeps the agent it was branched
        // under (recorded by the fork route) instead of the workspace default.
        let agent = resume_agent(id, None, default_agent);
        let session = match self
            .create(SessionOptions {
                resume: Some(id.to_owned()),
                cwd: Some(cwd),
                model,
                agent,
                permission_mode: permission_mode.clone(),
                ..Default::default()
            })
            .await
        {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!(target: log::SESS_LOAD, id, err = %e, "[sess-load] getOrResumeSession FAILED");
                return None;
            }
        };
        if let Some(pm) = permission_mode
            && session.permission_mode() != pm
            && let Err(e) = session.try_set_permission_mode(&pm, false).await
        {
            tracing::debug!(target: log::SESS_LOAD, id, err = %e, "[sess-load] getOrResumeSession FAILED");
            return None;
        }
        Some(session)
    }

    /// `resumePermissionMode` (CC 2.1.292 / 2.1.317 / 2.1.352): `plan` always
    /// survives a resume; Manual (`default`) survives when the user picked it
    /// from the mode selector (`user_picked`) and the workspace default isn't
    /// narrower (`plan`, `dontAsk`); otherwise the workspace default
    /// (`fallback`) applies.
    pub fn resume_permission_mode(
        &self,
        id: &str,
        cwd: &str,
        fallback: Option<String>,
    ) -> Option<String> {
        let persisted = persisted_permission_mode(id, cwd);
        let was = match self.get(id) {
            Some(s) => Some(s.permission_mode()),
            None => pick_recorded_permission_mode(
                last_recorded_permission_mode_at(id, cwd).as_ref(),
                persisted.as_ref(),
            ),
        };
        if was.as_deref() == Some("plan") {
            return Some("plan".into());
        }
        let user_picked_manual = was.as_deref() == Some("default")
            && persisted
                .as_ref()
                .is_some_and(|p| p.mode == "default" && p.user_picked);
        if user_picked_manual && !matches!(fallback.as_deref(), Some("plan" | "dontAsk")) {
            return Some("default".into());
        }
        fallback
    }

    /// `carryRewindPermissionMode(sourceId, forkId, {rewind})` (CC 2.1.354):
    /// a rewind (`rewind`, a fork with `upToMessageId`) or a `/fork` keeps
    /// the source's mode. The fresh fork id has no live session or mode
    /// record, so a resume would only see the truncated transcript: a
    /// user-picked Manual source reopened in the workspace default, and a
    /// source in plan rewound to a pre-plan prompt left plan. Resolved once,
    /// at fork time, into the fork's state-bag record:
    /// - on a rewind, a chosen prompt stamped plan turns plan on (a plain
    ///   `/fork`'s last stamp may predate a switch with no prompt after it);
    /// - else the source's current mode, limited to what a resume carries
    ///   ([`Self::resume_permission_mode`] with no fallback: plan, or a
    ///   user-picked Manual);
    /// - else nothing is written.
    ///
    /// The record is stamped strictly newer than the fork's last transcript
    /// stamp, so [`pick_recorded_permission_mode`] prefers it, and a prompt or
    /// switch in the fork afterwards supersedes it. Best-effort.
    pub fn carry_rewind_permission_mode(&self, source_id: &str, fork_id: &str, rewind: bool) {
        let source_cwd = match self.get(source_id) {
            Some(live) => Some(live.cwd.clone()),
            None => permission_mode_state_cwd(source_id),
        };
        let carried = source_cwd
            .filter(|c| !c.is_empty())
            .and_then(|c| self.resume_permission_mode(source_id, &c, None));
        let Some(fork_cwd) = permission_mode_state_cwd(fork_id).filter(|c| !c.is_empty()) else {
            return;
        };
        // A worktree fork's JSONL may sit under the source repo's project dir.
        let mut stamp = last_recorded_permission_mode_at(fork_id, &fork_cwd);
        if stamp.is_none()
            && let Some(cwd) = sessions_store::info(fork_id, None)
                .and_then(|i| i.cwd)
                .filter(|c| !c.is_empty() && *c != fork_cwd)
        {
            stamp = last_recorded_permission_mode_at(fork_id, &cwd);
        }
        let mode = match &stamp {
            Some(t) if rewind && t.mode == "plan" => Some("plan".to_owned()),
            _ => carried,
        };
        let Some(mode) = mode.filter(|m| m == "plan" || m == "default") else {
            return;
        };
        // `Math.max(Date.now(), (stamp?.at ?? 0) + 1)`.
        let after = stamp.and_then(|t| t.at).unwrap_or(0.0) + 1.0;
        let at = (crate::now_ms() as f64).max(after) as i64;
        let _ = crate::sessions_db::merge_session_state(
            &fork_cwd,
            fork_id,
            crate::permission_mode_record::permission_mode_record(&mode, at, mode == "default"),
        );
    }

    /// `carryForkGoal(sourceId, forkId)` (CC 2.1.354): a `/fork` or rewind
    /// carries a still-active goal (set, not ended) into the fork, under the
    /// cwd its resume reads; Claudius's `/goal` is a row in its own DB keyed
    /// by session id, so every fork dropped it. An ended goal isn't carried.
    /// Best-effort.
    pub fn carry_fork_goal(&self, source_id: &str, fork_id: &str) {
        let source_cwd = match self.get(source_id) {
            Some(live) => Some(live.cwd.clone()),
            None => permission_mode_state_cwd(source_id),
        };
        let Some(source_cwd) = source_cwd.filter(|c| !c.is_empty()) else {
            return;
        };
        let goal = crate::sessions_db::get_session_goal(&source_cwd, source_id);
        let Some(text) = goal.goal.filter(|_| !goal.achieved) else {
            return;
        };
        let Some(fork_cwd) = permission_mode_state_cwd(fork_id).filter(|c| !c.is_empty()) else {
            return;
        };
        let _ = crate::sessions_db::set_session_goal(&fork_cwd, fork_id, &text);
    }
}

/// `lastRecordedPermissionMode` — last top-level `permissionMode` stamped in
/// `projectRoot(cwd)/<id>.jsonl`.
pub fn last_recorded_permission_mode(id: &str, cwd: &str) -> Option<String> {
    last_recorded_permission_mode_at(id, cwd).map(|t| t.mode)
}

/// `persistedPermissionMode(id, cwd)`: the switch the session last recorded
/// in its state bag (CC 2.1.317), if it reads as one.
pub fn persisted_permission_mode(id: &str, cwd: &str) -> Option<PersistedMode> {
    read_permission_mode_record(&crate::sessions_db::get_session_state(cwd, id))
}

/// `lastRecordedPermissionModeAt` — [`last_recorded_permission_mode`] plus
/// when it was recorded: the line's own `timestamp` (`Date.parse`, epoch
/// ms), or `None` for an undated line or one `Date.parse` can't read. Only
/// the terminal CLI writes undated `permission-mode` lines (in its metadata
/// re-append, possibly long after the last dated line), so no other line's
/// time bounds it.
pub fn last_recorded_permission_mode_at(id: &str, cwd: &str) -> Option<TranscriptMode> {
    if !crate::is_safe_id(id) {
        return None;
    }
    let dir = paths::project_root(cwd);
    let file = paths::within(&dir, &format!("{id}.jsonl"))?;
    let f = std::fs::File::open(&file).ok()?;
    let mut last = None;
    // `jsonlLines(createReadStream(file, "utf8"))`: lossy UTF-8, `\n` only;
    // `JSON.parse` takes a lone surrogate escape.
    for line in crate::jsonl_lines::JsonlLines::new(f) {
        let Ok(line) = line else { return None };
        if !line.contains("\"permissionMode\"") {
            continue;
        }
        let Ok(entry) = claudius_agent::js::json_parse(&line) else {
            continue;
        };
        if entry.get("isSidechain") == Some(&Value::Bool(true)) {
            continue;
        }
        let t = entry.get("type").and_then(Value::as_str);
        if t != Some("user") && t != Some("permission-mode") {
            continue;
        }
        if let Some(pm) = entry.get("permissionMode").and_then(Value::as_str) {
            // `typeof entry.timestamp === "string" ? Date.parse(…) : NaN`.
            let at = entry
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(crate::js_date::date_parse)
                .map(|ms| ms as f64);
            last = Some(TranscriptMode {
                mode: pm.to_owned(),
                at,
            });
        }
    }
    last
}

/// `permissionModeStateCwd(id)`: the cwd `POST /api/sessions` resumes a
/// session under when the request names none (its registered `/fork`
/// worktree, else the cwd its transcript records), and so the key
/// `resumePermissionMode` reads the mode record with. Unlike
/// [`fork_agent_state_cwd`], a worktree session is keyed by the worktree.
pub fn permission_mode_state_cwd(id: &str) -> Option<String> {
    if let Some((cwd, _)) = crate::trusted_cwd::fork_worktree_cwd(id) {
        return Some(cwd);
    }
    sessions_store::info(id, None).and_then(|i| i.cwd)
}

// ────────────────────────── fork agent (CC 2.1.334) ──────────────────────────

/// `forkAgentRecord(agent)` (`lib/shared/fork-agent.ts`): state-bag patch
/// recording the agent a session should resume as; `null` records that the
/// user explicitly cleared it.
pub fn fork_agent_record(agent: Option<&str>) -> serde_json::Map<String, Value> {
    let mut patch = serde_json::Map::new();
    let val = match agent.filter(|a| !claudius_agent::js::trim(a).is_empty()) {
        Some(a) => Value::String(a.to_owned()),
        None => Value::Null,
    };
    patch.insert("agent".into(), val);
    patch
}

/// `readForkAgentRecord(state)`: returns:
/// - `Some(Some(name))` when a non-blank string agent was recorded
/// - `Some(None)` when the agent was explicitly cleared (`null`)
/// - `None` when nothing valid was recorded
pub fn read_fork_agent_record(state: &serde_json::Map<String, Value>) -> Option<Option<String>> {
    match state.get("agent")? {
        Value::Null => Some(None),
        Value::String(s) if !claudius_agent::js::trim(s).is_empty() => Some(Some(s.clone())),
        _ => None,
    }
}

/// `pickResumeAgent({ requested, recorded, fallback })`: precedence is
/// explicit request > recorded (where `Some(None)` means explicitly cleared,
/// beating workspace default) > workspace default.
pub fn pick_resume_agent(
    requested: Option<&str>,
    recorded: Option<Option<&str>>,
    fallback: Option<&str>,
) -> Option<String> {
    if let Some(req) = requested {
        return Some(req.to_owned());
    }
    if let Some(rec) = recorded {
        return rec.map(str::to_owned);
    }
    fallback.map(str::to_owned)
}

/// `forkAgentStateCwd(id)`: the cwd whose per-project DB holds a session's
/// state bag for the agent carried across `/fork`.
pub fn fork_agent_state_cwd(id: &str) -> Option<String> {
    if let Some((_, Some(source_cwd))) = crate::trusted_cwd::fork_worktree_cwd(id)
        && !source_cwd.is_empty()
    {
        return Some(source_cwd);
    }
    sessions_store::info(id, None)
        .and_then(|i| i.cwd)
        .filter(|c| !c.is_empty())
}

/// `persistedForkAgent(id)`: the agent recorded in a session's state bag.
pub fn persisted_fork_agent(id: &str) -> Option<Option<String>> {
    let cwd = fork_agent_state_cwd(id)?;
    let state = crate::sessions_db::get_session_state(&cwd, id);
    read_fork_agent_record(&state)
}

/// `resumeAgent(id, requested, fallback)` (CC 2.1.334).
pub fn resume_agent(id: &str, requested: Option<&str>, fallback: Option<&str>) -> Option<String> {
    let recorded = if requested.is_some() {
        None
    } else {
        persisted_fork_agent(id)
    };
    pick_resume_agent(requested, recorded.as_ref().map(|r| r.as_deref()), fallback)
}

/// `recordSessionAgent(id, agent)`: keep a session's agent record current when
/// the user switches or clears it (`Session::set_agent`). Best-effort.
pub fn record_session_agent(id: &str, agent: Option<&str>) {
    let Some(cwd) = fork_agent_state_cwd(id) else {
        return;
    };
    let _ = crate::sessions_db::merge_session_state(&cwd, id, fork_agent_record(agent));
}

// ───────────────────── resume gap (CC 2.1.327 / 2.1.329) ─────────────────────

const RESUME_GAP_TAIL: &str =
    " weren't loaded. Claude won't see them, so repeat anything it still needs.";

/// `RESUME_GAP_NOTICE`: the engine's sentence shown once at the top of a cut
/// resumed history (CC 2.1.329).
pub const RESUME_GAP_NOTICE: &str = "Earlier messages in this session weren't loaded. Claude won't see them, so repeat anything it still needs.";

/// `resumeGapNotice(lead = "Earlier messages in this session")`.
pub fn resume_gap_notice(lead: Option<&str>) -> String {
    format!(
        "{}{RESUME_GAP_TAIL}",
        lead.unwrap_or("Earlier messages in this session")
    )
}

/// `isEngineResumeGapNotice(msg)` (CC 2.1.332): true for the engine's own
/// `system`/`informational` resume-gap line (in either wording) so a session
/// already showing its own resume-gap row drops the duplicate.
pub fn is_engine_resume_gap_notice(msg: &Value) -> bool {
    let Some(m) = msg.as_object() else {
        return false;
    };
    if m.get("type").and_then(Value::as_str) != Some("system")
        || m.get("subtype").and_then(Value::as_str) != Some("informational")
    {
        return false;
    }
    let Some(content) = m.get("content").and_then(Value::as_str) else {
        return false;
    };
    content.ends_with(RESUME_GAP_TAIL)
        && (content.starts_with("Earlier messages in this session")
            || content.starts_with("Messages in this session from before "))
}

#[derive(Clone, Debug)]
struct LinkRow {
    parent: Option<String>,
    row_type: String,
    sidechain: bool,
    compact_summary: bool,
    pos: usize,
}

/// Parent links of every uuid-bearing row in a session's JSONL, plus the file
/// position of its first main-chain (non-sidechain) user/assistant row.
#[derive(Clone, Debug)]
pub struct TranscriptLinks {
    rows: HashMap<String, LinkRow>,
    first_turn_pos: usize,
}

fn is_chain_type(t: &str) -> bool {
    matches!(
        t,
        "user" | "assistant" | "progress" | "system" | "attachment"
    )
}

/// `readTranscriptLinks(file, projectsBase)`: build [`TranscriptLinks`] from a
/// session's JSONL in one streaming pass. `None` when outside `projects_base`
/// or unreadable.
pub fn read_transcript_links(
    file: &str,
    projects_base: Option<&std::path::Path>,
) -> Option<TranscriptLinks> {
    let base = projects_base
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::resumed_transcript::default_projects_base);
    let target = paths::within(&base, file)?;
    let f = std::fs::File::open(&target).ok()?;
    let mut rows: HashMap<String, LinkRow> = HashMap::new();
    let mut pos: usize = 0;
    for line in crate::jsonl_lines::JsonlLines::new(f) {
        let Ok(line) = line else { return None };
        pos += 1;
        if !line.contains("\"uuid\"") {
            continue;
        }
        let Ok(entry) = claudius_agent::js::json_parse(&line) else {
            continue;
        };
        let Some(uuid) = entry
            .get("uuid")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let parent = entry
            .get("parentUuid")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let row_type = entry
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let sidechain = entry.get("isSidechain") == Some(&Value::Bool(true));
        let compact_summary = entry.get("isCompactSummary") == Some(&Value::Bool(true));
        let first_pos = rows.get(uuid).map_or(pos, |r| r.pos);
        rows.insert(
            uuid.to_owned(),
            LinkRow {
                parent,
                row_type,
                sidechain,
                compact_summary,
                pos: first_pos,
            },
        );
    }
    let first_turn_pos = rows
        .values()
        .filter(|r| !r.sidechain && (r.row_type == "user" || r.row_type == "assistant"))
        .map(|r| r.pos)
        .min()
        .unwrap_or(usize::MAX);
    Some(TranscriptLinks {
        rows,
        first_turn_pos,
    })
}

/// `hasMissingParentAbove(links, firstLoadedUuid)` (CC 2.1.327).
pub fn has_missing_parent_above(links: &TranscriptLinks, first_loaded_uuid: &str) -> bool {
    let Some(mut row) = links.rows.get(first_loaded_uuid) else {
        return false;
    };
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    seen.insert(first_loaded_uuid);
    while let Some(parent) = row.parent.as_deref() {
        let Some(next) = links.rows.get(parent) else {
            break; // missing — `row` is the chain's root
        };
        if !is_chain_type(&next.row_type) || !seen.insert(parent) {
            return false;
        }
        row = next;
    }
    if row.parent.is_none() || row.sidechain {
        return false;
    }
    if row.row_type == "user" && row.compact_summary {
        return false;
    }
    row.pos > links.first_turn_pos
}

/// `transcriptHasMissingParent(file, firstLoadedUuid, projectsBase)`.
pub fn transcript_has_missing_parent(
    file: &str,
    first_loaded_uuid: &str,
    projects_base: Option<&std::path::Path>,
) -> bool {
    read_transcript_links(file, projects_base)
        .is_some_and(|links| has_missing_parent_above(&links, first_loaded_uuid))
}

#[cfg(test)]
mod r14z19_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fork_agent_record_and_precedence() {
        let rec = fork_agent_record(Some("reviewer"));
        assert_eq!(read_fork_agent_record(&rec), Some(Some("reviewer".into())));
        let cleared = fork_agent_record(None);
        assert_eq!(read_fork_agent_record(&cleared), Some(None));
        let blank = fork_agent_record(Some("   "));
        assert_eq!(read_fork_agent_record(&blank), Some(None));
        assert_eq!(read_fork_agent_record(&serde_json::Map::new()), None);

        // Precedence: requested > recorded (cleared beats fallback) > fallback.
        assert_eq!(
            pick_resume_agent(Some("req"), Some(Some("rec")), Some("fb")).as_deref(),
            Some("req")
        );
        assert_eq!(
            pick_resume_agent(None, Some(Some("rec")), Some("fb")).as_deref(),
            Some("rec")
        );
        assert_eq!(pick_resume_agent(None, Some(None), Some("fb")), None);
        assert_eq!(
            pick_resume_agent(None, None, Some("fb")).as_deref(),
            Some("fb")
        );
    }

    #[test]
    fn resume_gap_notice_and_missing_parent_detection() {
        assert_eq!(resume_gap_notice(None), RESUME_GAP_NOTICE);
        let dated = resume_gap_notice(Some("Messages in this session from before 10:00 AM"));
        assert!(is_engine_resume_gap_notice(&json!({
            "type": "system",
            "subtype": "informational",
            "content": RESUME_GAP_NOTICE,
        })));
        assert!(is_engine_resume_gap_notice(&json!({
            "type": "system",
            "subtype": "informational",
            "content": dated,
        })));
        assert!(!is_engine_resume_gap_notice(&json!({
            "type": "system",
            "subtype": "informational",
            "content": "something else",
        })));

        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let file = proj.join("cut.jsonl");
        let lines = [
            json!({"uuid": "u1", "parentUuid": null, "type": "user"}),
            json!({"uuid": "u2", "parentUuid": "missing-parent", "type": "user"}),
            json!({"uuid": "a2", "parentUuid": "u2", "type": "assistant"}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&file, body).unwrap();

        let links = read_transcript_links(&file.to_string_lossy(), Some(tmp.path())).unwrap();
        assert!(has_missing_parent_above(&links, "a2"));
        assert!(has_missing_parent_above(&links, "u2"));
        assert!(!has_missing_parent_above(&links, "u1"));
        assert!(!has_missing_parent_above(&links, "unknown"));
    }
}

/// The background-agent half of the idle-reap policy
/// (`tests/unit/session-manager.test.ts`, CC 2.1.319): a real session, not
/// started, fed the CLI's task events, on tokio's paused clock.
#[cfg(test)]
mod reap_background_agent_tests {
    use super::*;
    use crate::background_agent_keepalive::BACKGROUND_AGENT_KEEPALIVE_MS;
    use serde_json::json;
    use tokio::time::{Instant, sleep};

    const WINDOW_MS: u64 = 5_000;

    thread_local! {
        static START: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    }

    /// `Date.now()` moving with tokio's paused clock.
    fn paused_now() -> i64 {
        let start = START.with(std::cell::Cell::get).expect("started");
        1_000_000_000_000 + start.elapsed().as_millis() as i64
    }

    /// A manager with one registered session nobody watches, its first
    /// `window_ms` window just opened.
    fn unwatched(cwd: &tempfile::TempDir, window_ms: u64) -> (Arc<SessionManager>, Arc<Session>) {
        crate::session::tests::test_home();
        crate::session::tests::test_config_dir();
        START.with(|s| s.set(Some(Instant::now())));
        let mgr = Arc::new(SessionManager::default());
        *mgr.reap_ms_override.lock().unwrap() = Some(window_ms);
        let session = Session::new(SessionOptions {
            cwd: Some(cwd.path().display().to_string()),
            ..Default::default()
        })
        .unwrap();
        session.set_task_clock(paused_now);
        mgr.register(session.clone());
        (mgr, session)
    }

    fn task_event(session: &Session, subtype: &str, extra: Value) {
        let mut message = json!({"type": "system", "subtype": subtype, "task_id": "t1"});
        message
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        session.broadcast(json!({"type": "sdk", "message": message}));
    }

    fn start_agent(session: &Session) {
        task_event(
            session,
            "task_started",
            json!({"task_type": "local_agent", "is_backgrounded": true}),
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_live_background_agent_is_not_reaped_until_it_settles() {
        let cwd = tempfile::tempdir().unwrap();
        let (mgr, s) = unwatched(&cwd, WINDOW_MS);
        start_agent(&s);
        for i in 0..3 {
            sleep(Duration::from_millis(WINDOW_MS + 1)).await;
            assert!(mgr.get(&s.id).is_some(), "reaped in window {i}");
            assert!(!s.is_done());
        }
        task_event(&s, "task_notification", json!({"status": "completed"}));
        sleep(Duration::from_millis(WINDOW_MS + 1)).await;
        assert!(mgr.get(&s.id).is_none());
        assert!(s.is_done());
    }

    #[tokio::test(start_paused = true)]
    async fn tasks_that_are_not_live_background_agents_are_reaped_on_the_first_window() {
        for started in [
            json!({"task_type": "local_bash", "is_backgrounded": true}),
            json!({"task_type": "local_monitor", "is_backgrounded": true}),
            json!({"task_type": "mcp_task", "is_backgrounded": true}),
            json!({"task_type": "local_agent", "is_backgrounded": true, "ambient": true}),
            json!({"task_type": "local_agent"}),
        ] {
            let cwd = tempfile::tempdir().unwrap();
            let (mgr, s) = unwatched(&cwd, WINDOW_MS);
            task_event(&s, "task_started", started.clone());
            sleep(Duration::from_millis(WINDOW_MS - 1)).await;
            assert!(mgr.get(&s.id).is_some(), "reaped early: {started}");
            sleep(Duration::from_millis(2)).await;
            assert!(mgr.get(&s.id).is_none(), "kept: {started}");
        }
    }

    /// 4 h of silence, counted from the last task event, frees the session.
    #[tokio::test(start_paused = true)]
    async fn a_silent_background_agent_is_reaped_after_four_hours() {
        const HOUR_MS: u64 = 60 * 60 * 1000;
        assert_eq!(BACKGROUND_AGENT_KEEPALIVE_MS, 4 * HOUR_MS as i64);
        let cwd = tempfile::tempdir().unwrap();
        let (mgr, s) = unwatched(&cwd, HOUR_MS);
        start_agent(&s);
        // 2.5 h in, the agent reports progress: kept until 6.5 h, so the
        // window closing at 7 h is the first to reap it.
        sleep(Duration::from_millis(HOUR_MS * 5 / 2)).await;
        task_event(&s, "task_progress", json!({"summary": "Halfway"}));
        for hour in 3..=6 {
            sleep(Duration::from_millis(if hour == 3 {
                HOUR_MS / 2 + 60_000
            } else {
                HOUR_MS
            }))
            .await;
            assert!(mgr.get(&s.id).is_some(), "reaped at {hour} h");
        }
        sleep(Duration::from_millis(HOUR_MS)).await;
        assert!(mgr.get(&s.id).is_none());
        assert!(s.is_done());
    }
}
