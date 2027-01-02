//! Process-wide registry of live sessions — port of
//! `lib/server/session-manager.ts` + `lib/server/session-resume.ts`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use indexmap::{IndexMap, IndexSet};
use serde_json::Value;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::permission_mode_record::{
    PersistedMode, TranscriptMode, narrower, pick_recorded_permission_mode,
    read_permission_mode_record,
};
use crate::session::{
    EndIf, Ending, OnStarted, Replay, RuntimeOptions, Session, SessionError, SessionOptions, Wait,
};
use crate::session_locks::{self, LockIdentity, SessionOwnedError, SessionOwner};
use crate::{log, paths, sessions_store, trusted_cwd, workspace_start};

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

/// What a start came to, once it's over.
type StartResult = Result<Arc<Session>, CreateError>;
type Started = watch::Receiver<Option<StartResult>>;

/// A start in flight, from before its first wait until its session is bound
/// or has failed. It may still be waiting for the id's old CLI to exit.
struct Starting {
    token: u64,
    done: Started,
    /// Set by [`SessionManager::hold`]: end the session instead of binding it.
    cancel: CancellationToken,
    session: Arc<Session>,
    /// A dead session's rebuild ([`SessionManager::restart_if_dead`]).
    dead_restart: bool,
}

/// An id no CLI may start on yet: its last session is unbound, but that
/// session's CLI may still be writing the transcript. `end()` waits for
/// nothing in the TS, so it has no such state.
struct Closing {
    token: u64,
    cwd: String,
    /// Closed once the CLI is gone and its session lock released.
    done: watch::Receiver<()>,
}

/// Takes its [`Closing`] entry out when dropped, then wakes who waits on it.
struct ClosingGuard {
    mgr: Arc<SessionManager>,
    id: String,
    token: u64,
    _done: watch::Sender<()>,
}

impl Drop for ClosingGuard {
    fn drop(&mut self) {
        let mut inner = self.mgr.inner_unpoisoned();
        if inner.closing.get(&self.id).map(|c| c.token) == Some(self.token) {
            inner.closing.remove(&self.id);
        }
    }
}

/// [`SessionManager::hold`]: until it's dropped, the id has no session, no
/// CLI, and none can start.
pub struct Hold {
    mgr: Arc<SessionManager>,
    id: String,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut inner = self.mgr.inner_unpoisoned();
        if let Some((count, _)) = inner.holds.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                inner.holds.remove(&self.id);
            }
        }
    }
}

/// [`SessionManager::hold`] refused: the session is mid-turn, waiting on a
/// prompt or running background agents.
#[derive(Debug, PartialEq, Eq)]
pub struct Busy;

/// The side of a [`Starting`] entry that does the work. Dropped before
/// [`Self::bind`] or [`Self::fail`] (a panic in `start()`), it closes the
/// half-started session and clears the entry, so the id isn't stuck.
struct StartTicket {
    mgr: Arc<SessionManager>,
    session: Arc<Session>,
    token: u64,
    cancel: CancellationToken,
    done: watch::Sender<Option<StartResult>>,
    /// The old CLI to wait for.
    closing: Option<watch::Receiver<()>>,
    /// The session this start replaces, whose tabs are still on it.
    replaced: Option<Arc<Session>>,
    /// It was dead, so it is bound again if this start fails.
    dead: bool,
    settled: bool,
}

impl StartTicket {
    /// Publish the started session, unless the start was cancelled.
    fn bind(mut self) -> Result<(), StartTicket> {
        let mgr = self.mgr.clone();
        {
            let mut inner = mgr.inner_unpoisoned();
            if self.cancel.is_cancelled() {
                drop(inner);
                return Err(self);
            }
            self.clear(&mut inner);
            mgr.register_in(&mut inner, self.session.clone());
        }
        // The old instance is finished: let its tabs reconnect and bind to
        // the new session.
        if let Some(old) = self.replaced.take() {
            old.close_streams();
        }
        let _ = self.done.send(Some(Ok(self.session.clone())));
        Ok(())
    }

    fn fail(mut self, error: CreateError) {
        let mgr = self.mgr.clone();
        let dead = self.replaced.take_if(|_| self.dead);
        {
            let mut inner = mgr.inner_unpoisoned();
            self.clear(&mut inner);
            // The rebuild failed (a CLI that dies on boot, an unreadable
            // settings.json). Keep the dead instance bound: read-only routes
            // and its still-attached streams need something to talk to, and
            // the write routes report the failure. Its streams stay open,
            // because closing them would only reconnect into another doomed
            // restart.
            if let Some(dead) = dead {
                if self.cancel.is_cancelled() {
                    self.replaced = Some(dead);
                } else {
                    mgr.register_in(&mut inner, dead);
                }
            }
        }
        if let Some(old) = self.replaced.take() {
            old.replace_failed(&error);
        }
        let _ = self.done.send(Some(Err(error)));
    }

    fn clear(&mut self, inner: &mut Inner) {
        self.settled = true;
        let id = &self.session.id;
        if inner.starting.get(id).map(|s| s.token) == Some(self.token) {
            inner.starting.remove(id);
        }
    }
}

impl Drop for StartTicket {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        if let Some(old) = self.replaced.take() {
            old.close_streams();
        }
        let mgr = self.mgr.clone();
        let session = self.session.clone();
        let closing = {
            let mut inner = mgr.inner_unpoisoned();
            self.clear(&mut inner);
            mgr.closing_in(&mut inner, &session.id, &session.cwd)
        };
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                session.end().await;
                mgr.closed(&session, closing);
            });
        }
    }
}

#[derive(Default)]
struct Inner {
    /// In the order they were registered (a JS `Map`).
    sessions: indexmap::IndexMap<String, Arc<Session>>,
    /// An id is in at most one of `sessions` and `starting`. `closing` goes
    /// with neither, or with a start waiting for it.
    starting: HashMap<String, Starting>,
    closing: HashMap<String, Closing>,
    /// Ids with a [`Hold`] taken or being taken: how many, and what's dropped
    /// with the last one.
    holds: HashMap<String, (usize, watch::Sender<()>)>,
    next_token: u64,
    /// [`SessionManager::close_all`] is running: nothing starts.
    stopping: bool,
    /// [`SessionManager::refuse_starts`] was called.
    exiting: bool,
    reap_timers: HashMap<String, JoinHandle<()>>,
    watchers: HashMap<String, JoinHandle<()>>,
    /// `thinkingRecoveryAttempts`: consecutive thinking-replay rebuilds per
    /// id, kept across the rebuilds and cleared by a successful turn.
    /// With it, `thinkingRecoveryDropped` (CC 2.1.349): the tool calls dropped
    /// by those rebuilds, without duplicates. Each rewind also cuts the previous
    /// attempt and the reminder on its prompt, so attempt 3 would otherwise
    /// not hear about attempt 1's edits. The chat rebuilt last comes last; only
    /// the last [`RECOVERIES_KEPT`] are kept (GP09).
    thinking_recoveries: IndexMap<String, (u32, IndexSet<String>)>,
    /// `deadRestartAttempts`: consecutive dead-CLI restarts per id and when
    /// the last one was tried, cleared by a successful turn and refilled
    /// after [`DEAD_RESTART_COOLDOWN_MS`].
    dead_restart_attempts: HashMap<String, (u32, i64)>,
    /// U23a: the every-5 s re-check of this manager's session locks, armed
    /// with the first registered session.
    claim_timer: Option<JoinHandle<()>>,
}

/// How many chats' rebuild counts are kept: a chat whose last turn failed and
/// that is never opened again would keep its own (GP09).
const RECOVERIES_KEPT: usize = 256;

/// Counts a thinking-replay rebuild of `id`: every tool call dropped since its
/// last good turn, or `None` at the cap.
fn note_recovery(
    kept: &mut IndexMap<String, (u32, IndexSet<String>)>,
    id: &str,
    dropped_now: &[String],
) -> Option<Vec<String>> {
    let (attempts, mut dropped) = kept.shift_remove(id).unwrap_or_default();
    let refused = attempts >= MAX_THINKING_RECOVERY_ATTEMPTS;
    if !refused {
        dropped.extend(dropped_now.iter().cloned());
    }
    let all = (!refused).then(|| dropped.iter().cloned().collect());
    while kept.len() >= RECOVERIES_KEPT {
        kept.shift_remove_index(0);
    }
    kept.insert(id.to_owned(), (attempts + u32::from(!refused), dropped));
    all
}

/// Counts a dead-CLI restart. An entry past the cooldown counts for nothing,
/// and would stay for a chat that is never opened again (GP09).
fn note_dead_restart(attempts: &mut HashMap<String, (u32, i64)>, id: &str, count: u32, now: i64) {
    attempts.retain(|_, (_, at)| now - *at < DEAD_RESTART_COOLDOWN_MS);
    attempts.insert(id.to_owned(), (count, now));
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

#[derive(Clone, Debug, thiserror::Error)]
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
    /// The chat was deleted or moved while its session was starting
    /// ([`SessionManager::hold`]).
    #[error("session not found")]
    Removed,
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

/// How long [`SessionManager::close_all`] waits: past the SIGKILL, which
/// comes 2 s into the host's exit (`claudius_agent::begin_exit`).
pub const CLOSE_ALL_MS: u64 = 10_000;

fn is_bound(inner: &Inner, session: &Arc<Session>) -> bool {
    inner
        .sessions
        .get(&session.id)
        .is_some_and(|s| Arc::ptr_eq(s, session))
}

fn cancel_reap_in(inner: &mut Inner, id: &str) {
    if let Some(t) = inner.reap_timers.remove(id) {
        t.abort();
    }
}

async fn settled(mut start: Started) -> StartResult {
    match start.wait_for(Option::is_some).await {
        Ok(res) => res.clone().expect("waited for it"),
        Err(e) => Err(CreateError::Start(e.to_string())),
    }
}

/// Wait for a [`Closing`] entry's sender to drop.
async fn gone(mut done: watch::Receiver<()>) {
    while done.changed().await.is_ok() {}
}

/// The rest of `create`, on its own task: a TS promise runs to the end
/// whoever awaits it, so a request dropped halfway (a closed tab) can't
/// leave the id taken.
async fn run_start(mut ticket: StartTicket, takeover: bool, mut on_started: Option<OnStarted>) {
    // Two CLIs on one transcript would both append to it.
    if let Some(done) = ticket.closing.take() {
        gone(done).await;
    }
    if ticket.cancel.is_cancelled() {
        return ticket.fail(CreateError::Removed);
    }
    let session = ticket.session.clone();
    // U23a: own the session before its CLI spawns: a second `--resume` of a
    // transcript another process is writing would append to it.
    let me = ticket.mgr.lock_identity();
    let (id, who) = (session.id.clone(), me.clone());
    crate::off_workers(move || session_locks::end_left_cli(&id, &who)).await;
    if let Err(e) = session_locks::acquire_session_lock(&session.id, takeover, &me) {
        return ticket.fail(e.into());
    }
    session.start_with(&mut on_started, &ticket.cancel).await;
    if let Some(pid) = session.cli_pid() {
        let (id, who) = (session.id.clone(), me.clone());
        tokio::task::spawn_blocking(move || session_locks::note_cli(&id, &who, pid));
    }
    let (ticket, error) = match session.take_start_error() {
        // `start()` threw: end what it set up and fail the create, and every
        // create waiting on it.
        Some((name, message)) => (ticket, CreateError::Threw { name, message }),
        None => {
            if let Some(f) = on_started {
                f(&session);
            }
            match ticket.bind() {
                Ok(()) => return,
                Err(ticket) => (ticket, CreateError::Removed),
            }
        }
    };
    session.end().await;
    session_locks::release_session_lock(&session.id, &me);
    ticket.fail(error);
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
    pub fn lock_identity(&self) -> LockIdentity {
        self.lock_identity
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(session_locks::self_identity)
    }

    /// `create({ ...opts, takeover })`: U23a's `takeover` resumes a session
    /// another Claudius process owns (its "Take over"); without it that
    /// resume fails with [`CreateError::Owned`]. Never part of
    /// [`SessionOptions`], so a rebuild can't carry it.
    pub async fn create_with(
        self: &Arc<Self>,
        opts: SessionOptions,
        takeover: bool,
    ) -> Result<Arc<Session>, CreateError> {
        // As `Session::new` picks the id; a fresh one is nobody else's.
        let id = opts.id.clone().or_else(|| opts.resume.clone());
        loop {
            let join = {
                let mut inner = self.inner_unpoisoned();
                let id = id.as_deref().unwrap_or_default();
                if let Some(s) = inner.sessions.get(id).cloned() {
                    cancel_reap_in(&mut inner, id);
                    return Ok(s);
                }
                inner.starting.get(id).map(|s| s.done.clone())
            };
            if let Some(start) = join {
                match settled(start).await {
                    // That start wasn't allowed to take the session over.
                    Err(CreateError::Owned(_)) if takeover => continue,
                    res => return res,
                }
            }
            let session = self.new_session(opts.clone())?;
            let (ticket, done) = {
                let mut inner = self.inner_unpoisoned();
                // Checked again: another caller may have got here first.
                if inner.sessions.contains_key(&session.id)
                    || inner.starting.contains_key(&session.id)
                {
                    continue;
                }
                self.starting_in(&mut inner, session, None, false)?
            };
            tokio::spawn(run_start(ticket, takeover, None));
            return settled(done).await;
        }
    }

    fn new_session(
        self: &Arc<Self>,
        mut opts: SessionOptions,
    ) -> Result<Arc<Session>, CreateError> {
        if opts.runtime.claude_bin.is_none() && opts.runtime.env_override.is_none() {
            opts.runtime = self
                .runtime
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
        }
        let session = Session::new(opts)?;
        session.attach_manager(Arc::downgrade(self));
        Ok(session)
    }

    /// Reserve the id for `session`'s start. The caller holds the lock it
    /// saw the id free under, and spawns [`run_start`] once it's released.
    fn starting_in(
        self: &Arc<Self>,
        inner: &mut Inner,
        session: Arc<Session>,
        replaced: Option<Arc<Session>>,
        dead: bool,
    ) -> Result<(StartTicket, Started), CreateError> {
        if inner.stopping || inner.exiting {
            return Err(CreateError::Start("the server is shutting down".into()));
        }
        if inner.holds.contains_key(&session.id) {
            return Err(CreateError::Removed);
        }
        let closing = inner.closing.get(&session.id).map(|c| c.done.clone());
        inner.next_token += 1;
        let (token, cancel) = (inner.next_token, CancellationToken::new());
        let (tx, done) = watch::channel(None);
        inner.starting.insert(
            session.id.clone(),
            Starting {
                token,
                done: done.clone(),
                cancel: cancel.clone(),
                session: session.clone(),
                dead_restart: dead,
            },
        );
        let ticket = StartTicket {
            mgr: self.clone(),
            session,
            token,
            cancel,
            done: tx,
            closing,
            replaced,
            dead,
            settled: false,
        };
        Ok((ticket, done))
    }

    /// A panic under this lock must not take every chat with it: each step
    /// leaves the maps as they can be read.
    fn inner_unpoisoned(&self) -> std::sync::MutexGuard<'_, Inner> {
        crate::blocking::lock(&self.inner).unwrap_or_else(PoisonError::into_inner)
    }

    /// `register(session)`: publish a started session and wire its idle
    /// reaping. Also puts back a dead session whose rebuild failed.
    #[cfg(test)]
    fn register(self: &Arc<Self>, session: Arc<Session>) {
        self.register_in(&mut self.inner_unpoisoned(), session);
    }

    fn register_in(self: &Arc<Self>, inner: &mut Inner, session: Arc<Session>) {
        let id = session.id.clone();
        inner.sessions.insert(id.clone(), session.clone());
        // onSubscriberCountChange → (re)arm or cancel the idle reaper.
        let mut counts = session.subscriber_count_watch();
        let me = Arc::downgrade(self);
        let of = Arc::downgrade(&session);
        let watcher = tokio::spawn(async move {
            while counts.changed().await.is_ok() {
                let n = *counts.borrow();
                let (Some(m), Some(s)) = (me.upgrade(), of.upgrade()) else {
                    break;
                };
                let mut inner = m.inner_unpoisoned();
                if !is_bound(&inner, &s) {
                    break;
                }
                if n > 0 {
                    cancel_reap_in(&mut inner, &s.id);
                } else {
                    m.schedule_reap_in(&mut inner, &s);
                }
            }
        });
        if let Some(old) = inner.watchers.insert(id, watcher) {
            old.abort();
        }
        self.schedule_reap_in(inner, &session);
        self.arm_claim_timer_in(inner);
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
        let bound = self
            .get(&session.id)
            .filter(|s| std::ptr::eq(Arc::as_ptr(s), session))?;
        let owner = session_locks::check_session_lock(&session.id, &self.lock_identity())?;
        session.announce_claim_lost(&owner);
        self.close(&bound, EndIf::Always);
        Some(owner)
    }

    fn arm_claim_timer_in(self: &Arc<Self>, inner: &mut Inner) {
        if inner.claim_timer.is_some() {
            return;
        }
        let me = Arc::downgrade(self);
        inner.claim_timer = Some(tokio::spawn(async move {
            let every = Duration::from_millis(session_locks::CLAIM_CHECK_MS);
            loop {
                tokio::time::sleep(every).await;
                let Some(m) = me.upgrade() else { return };
                let mut live = m.list();
                live.retain(|s| m.check_claim(s).is_none() && !s.is_dead());
                if !live.is_empty() {
                    m.look_elsewhere(live.clone()).await;
                }
                for s in live {
                    // What waited may be over (GF1033).
                    let waits = s.waits_for_restart() && s.has_message_to_send();
                    if waits && !s.is_open_elsewhere() && !s.has_running_work() {
                        let m = m.clone();
                        tokio::spawn(async move { m.for_send(&s.id, false).await.map(drop) });
                    }
                }
                let mut inner = m.inner_unpoisoned();
                if inner.sessions.is_empty() {
                    inner.claim_timer = None;
                    return;
                }
            }
        }));
    }

    /// The session bound to `id`: started, and not closing.
    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.inner_unpoisoned().sessions.get(id).cloned()
    }

    /// `[...this.sessions.values()]`: registration order (a failed rebuild
    /// puts its dead session back last).
    pub fn list(&self) -> Vec<Arc<Session>> {
        self.inner_unpoisoned().sessions.values().cloned().collect()
    }

    pub fn sessions_by_cwd(&self, cwd: &str) -> Vec<Arc<Session>> {
        let same = self.spellings_of(cwd);
        let mut all = self.list();
        all.retain(|s| same.contains(&s.cwd));
        all
    }

    /// `cwd`, and the other names it has among this manager's chats (GF803).
    fn spellings_of(&self, cwd: &str) -> HashSet<String> {
        let mut all: HashSet<String> = {
            let inner = self.inner_unpoisoned();
            let bound = inner.sessions.values().map(|s| &s.cwd);
            let starting = inner.starting.values().map(|s| &s.session.cwd);
            let closing = inner.closing.values().map(|c| &c.cwd);
            bound.chain(starting).chain(closing).cloned().collect()
        };
        all.remove(cwd);
        // Not under the lock: a folder may not answer.
        let mut asked = vec![cwd.to_owned()];
        asked.extend(all);
        if asked.len() == 1 {
            return asked.into_iter().collect();
        }
        let real = crate::blocking::wait(|| {
            claudius_agent::folder::real_paths(&asked, claudius_agent::folder::ALIAS)
        });
        let mut real = real.into_iter().map(Result::ok);
        let own = real.next().flatten();
        let mut names = asked.into_iter();
        let cwd = names.next();
        let same = names.zip(real).filter(|(_, r)| r.is_some() && *r == own);
        cwd.into_iter().chain(same.map(|(name, _)| name)).collect()
    }

    /// Every chat, those still starting too.
    pub fn list_with_starting(&self) -> Vec<Arc<Session>> {
        let inner = self.inner_unpoisoned();
        let starting = inner.starting.values().map(|s| &s.session);
        inner.sessions.values().chain(starting).cloned().collect()
    }

    /// Whether `session` is the one bound to its id. A caller that got it
    /// from [`Self::get`] a moment ago checks this after acting on it: false
    /// means it was closed or replaced meanwhile.
    pub fn is_bound(&self, session: &Arc<Session>) -> bool {
        is_bound(&self.inner_unpoisoned(), session)
    }

    /// Whether this process runs `id`'s CLI, or is about to: bound, starting
    /// or still closing.
    pub fn hosts(&self, id: &str) -> bool {
        let inner = self.inner_unpoisoned();
        inner.sessions.contains_key(id)
            || inner.starting.contains_key(id)
            || inner.closing.contains_key(id)
    }

    /// The session bound to `id`, once any start in flight is over.
    pub async fn bound(&self, id: &str) -> Option<Arc<Session>> {
        loop {
            let start = {
                let inner = self.inner_unpoisoned();
                match inner.starting.get(id) {
                    Some(s) => s.done.clone(),
                    None => return inner.sessions.get(id).cloned(),
                }
            };
            let _ = settled(start).await;
        }
    }

    /// Every id with a session in `cwd`: bound, starting or still closing.
    pub fn ids_in_cwd(&self, cwd: &str) -> Vec<String> {
        let same = self.spellings_of(cwd);
        let inner = self.inner_unpoisoned();
        let bound = inner.sessions.values();
        let starting = inner.starting.values().map(|s| &s.session);
        let closing = inner.closing.iter().filter(|(_, c)| same.contains(&c.cwd));
        let mut ids: Vec<String> = bound
            .chain(starting)
            .filter(|s| same.contains(&s.cwd))
            .map(|s| s.id.clone())
            .chain(closing.map(|(id, _)| id.clone()))
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// Unbind `session` and end it, in one step under the lock: from here on
    /// a request for the id finds the next session or none, never one that
    /// drops what it's sent. `None` when it isn't the one bound, or `when`
    /// no longer holds. The caller spawns [`Self::finish_close`].
    ///
    /// `ending` is the session's [`Session::try_ending`], got under the same
    /// lock. When there is none the caller drops the lock, waits for the
    /// session and looks again: a chat that is held for long must not hold up
    /// the others (GF891).
    fn unbind_in(
        self: &Arc<Self>,
        inner: &mut Inner,
        session: &Arc<Session>,
        ending: Ending<'_>,
        when: EndIf,
    ) -> Option<ClosingGuard> {
        if !is_bound(inner, session) || !ending.mark(when) {
            return None;
        }
        let id = &session.id;
        inner.sessions.shift_remove(id);
        cancel_reap_in(inner, id);
        if let Some(w) = inner.watchers.remove(id) {
            w.abort();
        }
        Some(self.closing_in(inner, id, &session.cwd))
    }

    fn closing_in(self: &Arc<Self>, inner: &mut Inner, id: &str, cwd: &str) -> ClosingGuard {
        inner.next_token += 1;
        let token = inner.next_token;
        let (tx, done) = watch::channel(());
        inner.closing.insert(
            id.to_owned(),
            Closing {
                token,
                cwd: cwd.to_owned(),
                done,
            },
        );
        ClosingGuard {
            mgr: self.clone(),
            id: id.to_owned(),
            token,
            _done: tx,
        }
    }

    /// Wait for an ended session's CLI on its own task, whoever asked for
    /// the close and however long the CLI takes.
    fn finish_close(self: &Arc<Self>, session: Arc<Session>, closing: ClosingGuard) {
        let me = self.clone();
        tokio::spawn(async move {
            session.finish_end().await;
            me.closed(&session, closing);
        });
    }

    /// The CLI is gone. The lock goes first: a start waiting on `closing`
    /// takes it again. U23a: a lock another process took over stays theirs.
    fn closed(&self, session: &Session, closing: ClosingGuard) {
        session_locks::release_session_lock(&session.id, &self.lock_identity());
        drop(closing);
    }

    /// Close this very session, not whichever is bound to its id by now.
    /// False when it wasn't closed ([`Self::unbind_in`]).
    fn close(self: &Arc<Self>, session: &Arc<Session>, when: EndIf) -> bool {
        let closing = loop {
            let mut inner = self.inner_unpoisoned();
            if !is_bound(&inner, session) {
                return false;
            }
            let Some(ending) = session.try_ending() else {
                drop(inner);
                session.wait_ending();
                continue;
            };
            break self.unbind_in(&mut inner, session, ending, when);
        };
        let Some(closing) = closing else { return false };
        self.finish_close(session.clone(), closing);
        true
    }

    /// End `session` unless it's mid-turn, waiting on a prompt or running
    /// background agents (then
    /// false), without waiting for its CLI. True too when it's closed already.
    pub fn close_if_idle(self: &Arc<Self>, session: &Arc<Session>) -> bool {
        self.close(session, EndIf::Idle) || !self.is_bound(session)
    }

    /// `remove(id)`: end the bound session, and return once the id's CLI has
    /// exited. A start in flight is left alone, as in the TS.
    pub async fn remove(self: &Arc<Self>, id: &str) {
        if let Some(session) = self.get(id) {
            self.close(&session, EndIf::Always);
        }
        self.wait_closed(id).await;
    }

    /// Wait until no CLI is closing on `id` and no [`Hold`] is on it. True
    /// when there was one: the chat may be deleted, or in another folder.
    pub async fn wait_closed(&self, id: &str) -> bool {
        let mut held = false;
        loop {
            let done = {
                let inner = self.inner_unpoisoned();
                match (inner.closing.get(id), inner.holds.get(id)) {
                    (Some(c), _) => c.done.clone(),
                    (None, Some((_, release))) => {
                        held = true;
                        release.subscribe()
                    }
                    (None, None) => return held,
                }
            };
            gone(done).await;
        }
    }

    /// End whatever `id` runs and keep anything from starting on it until
    /// the [`Hold`] is dropped, for a delete or a move of its transcript. A
    /// start in flight is called off ([`CreateError::Removed`]), or a tab
    /// reconnecting during the close would bring the chat back.
    pub async fn hold(self: &Arc<Self>, id: &str) -> Result<Hold, Busy> {
        // Announced before the waits below: whoever waits for the same CLI
        // to exit must not get in first.
        let hold = {
            let mut inner = self.inner_unpoisoned();
            let entry = inner.holds.entry(id.to_owned());
            entry.or_insert_with(|| (0, watch::channel(()).0)).0 += 1;
            Hold {
                mgr: self.clone(),
                id: id.to_owned(),
            }
        };
        loop {
            let (start, closing, ended, busy) = {
                let mut inner = self.inner_unpoisoned();
                if let Some(s) = inner.starting.get(id) {
                    s.cancel.cancel();
                    (Some(s.done.clone()), None, None, None)
                } else if let Some(s) = inner.sessions.get(id).cloned() {
                    let guard = s
                        .try_ending()
                        .map(|ending| self.unbind_in(&mut inner, &s, ending, EndIf::Idle));
                    match guard {
                        Some(Some(guard)) => (None, None, Some((s, guard)), None),
                        Some(None) => {
                            // `hold` locks as it drops.
                            drop(inner);
                            return Err(Busy);
                        }
                        None => (None, None, None, Some(s)),
                    }
                } else if let Some(c) = inner.closing.get(id) {
                    (None, Some(c.done.clone()), None, None)
                } else {
                    drop(inner);
                    return Ok(hold);
                }
            };
            if let Some(session) = busy {
                session.wait_ending();
            }
            if let Some((session, guard)) = ended {
                // Its tabs connect again, and wait for the hold's end.
                session.close_streams();
                self.finish_close(session, guard);
            }
            if let Some(start) = start {
                let _ = settled(start).await;
            }
            if let Some(done) = closing {
                gone(done).await;
            }
        }
    }

    /// Nothing starts from here on: the process is exiting, and a request
    /// served meanwhile must not leave a CLI behind.
    pub fn refuse_starts(&self) {
        self.inner_unpoisoned().exiting = true;
    }

    /// End every session for the host's exit: the bound ones, those still
    /// starting, and those already closing. Returns once their CLIs have
    /// exited, or after [`CLOSE_ALL_MS`].
    pub async fn close_all(self: &Arc<Self>) {
        let live: Vec<Arc<Session>> = {
            let mut inner = self.inner_unpoisoned();
            inner.stopping = true;
            inner.starting.values().for_each(|s| s.cancel.cancel());
            inner.sessions.values().cloned().collect()
        };
        for s in &live {
            self.close(s, EndIf::Always);
        }
        let all = async {
            loop {
                let (start, closing) = {
                    let inner = self.inner_unpoisoned();
                    (
                        inner.starting.values().next().map(|s| s.done.clone()),
                        inner.closing.values().next().map(|c| c.done.clone()),
                    )
                };
                match (start, closing) {
                    (Some(start), _) => drop(settled(start).await),
                    (None, Some(done)) => gone(done).await,
                    (None, None) => return,
                }
            }
        };
        let _ = tokio::time::timeout(Duration::from_millis(CLOSE_ALL_MS), all).await;
        self.inner_unpoisoned().stopping = false;
    }

    /// Replace `old` with a new session under the same id, resumed with
    /// `opts`: the id goes from `old` to the new start in one step, and the
    /// start waits for `old`'s CLI. `None` when `old` is no longer bound, or
    /// when `when` or `admit` (asked in the same step, once, with both locks
    /// held) refuses.
    fn rebuild(
        self: &Arc<Self>,
        old: &Arc<Session>,
        opts: SessionOptions,
        dead: bool,
        when: EndIf,
        on_started: Option<OnStarted>,
        admit: impl FnOnce(&mut Inner) -> bool,
    ) -> Result<Option<Started>, CreateError> {
        let session = self.new_session(SessionOptions {
            resume: Some(old.id.clone()),
            ..opts
        })?;
        session.keep_tool_budget(old);
        let (closing, ticket, done) = loop {
            let mut inner = self.inner_unpoisoned();
            if !is_bound(&inner, old) {
                return Ok(None);
            }
            let Some(ending) = old.try_ending() else {
                drop(inner);
                old.wait_ending();
                continue;
            };
            if !admit(&mut inner) {
                return Ok(None);
            }
            let Some(closing) = self.unbind_in(&mut inner, old, ending, when) else {
                return Ok(None);
            };
            match self.starting_in(&mut inner, session, Some(old.clone()), dead) {
                Ok((ticket, done)) => break (closing, ticket, done),
                Err(e) => {
                    drop(inner);
                    self.finish_close(old.clone(), closing);
                    old.replace_failed(&e);
                    return Err(e);
                }
            }
        };
        self.finish_close(old.clone(), closing);
        tokio::spawn(run_start(ticket, false, on_started));
        Ok(Some(done))
    }

    /// `recoverInPlace(id, { resumeAt, replay, droppedToolUses })`: rebuild a
    /// session wedged by the thinking-block replay 400 under the same id (so
    /// open tabs keep their URL and reconnect), resumed at `resume_at` so the
    /// poisoned turn is dropped, then send `replay` again (with a next-turn
    /// reminder listing the tool calls dropped by this and the previous
    /// attempts in a row, if any, CC 2.1.349).
    /// Capped at [`MAX_THINKING_RECOVERY_ATTEMPTS`] in a row, so a turn that
    /// re-poisons on replay surfaces instead of looping.
    pub async fn recover_in_place(
        self: &Arc<Self>,
        id: &str,
        resume_at: &str,
        replay: impl Into<Replay>,
        dropped_tool_uses: &[String],
    ) -> Result<(), RecoverError> {
        // The CLI can refuse the prompt before its session is bound.
        let Some(old) = self.bound(id).await else {
            return Err(RecoverError::Gone);
        };
        let dropped: Vec<String> = {
            let mut inner = self.inner_unpoisoned();
            note_recovery(&mut inner.thinking_recoveries, id, dropped_tool_uses)
                .ok_or(RecoverError::MaxAttempts)?
        };
        // CC 2.1.349: queue the "may have run already" note on the NEW instance
        // before re-sending the prompt so send_input drains it onto the queued
        // content only (never the visible echo). Both before the session is
        // bound, so a message waiting for it comes after the prompt.
        let replay = replay.into();
        let resend = move |session: &Session| {
            if let Some(body) = crate::thinking_replay::build_replayed_turn_reminder(&dropped) {
                session.queue_reminder(&body);
            }
            session.send_again(replay);
        };
        let opts = SessionOptions {
            resume_session_at: Some(resume_at.to_owned()),
            ..old.rebuild_options()
        };
        match self.rebuild(
            &old,
            opts,
            false,
            EndIf::Always,
            Some(Box::new(resend)),
            |_| true,
        )? {
            Some(start) => settled(start).await?,
            None => return Err(RecoverError::Gone),
        };
        Ok(())
    }

    /// `restartInPlace(id)`: the account switch's rebuild under the same id,
    /// resumed from the whole transcript with nothing re-sent and no cap. One
    /// that meets another start waits and rebuilds that session too: it may
    /// run under the old account.
    pub async fn restart_in_place(self: &Arc<Self>, id: &str) -> Result<(), RecoverError> {
        loop {
            let Some(old) = self.bound(id).await else {
                return Err(RecoverError::Gone);
            };
            let opts = old.rebuild_options();
            let rebuilt = self.rebuild(&old, opts, false, EndIf::Always, None, |_| true)?;
            if let Some(start) = rebuilt {
                settled(start).await?;
                return Ok(());
            }
        }
    }

    /// `noteThinkingRecoverySuccess(id)`: a clean turn (no `is_error`) clears
    /// the consecutive-recovery count and the tool calls those attempts
    /// dropped.
    pub fn note_thinking_recovery_success(&self, id: &str) {
        let mut inner = self.inner_unpoisoned();
        inner.thinking_recoveries.shift_remove(id);
        // A turn completed, so the CLI is healthy again: the dead-restart
        // budget goes too (CC 2.1.311).
        inner.dead_restart_attempts.remove(id);
    }

    /// `Date.now()` as the dead-restart budget reads it.
    fn dead_now(&self) -> i64 {
        match self
            .dead_restart_clock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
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
    /// `get(id)`: the id is unbound while a rebuild runs, and only this joins
    /// the one in flight. That includes an account switch or a recovery,
    /// which the TS answers with a 404: there it only takes the new session's
    /// start, here the old CLI's exit too (GF78).
    pub async fn restart_if_dead(
        self: &Arc<Self>,
        id: &str,
        passive: bool,
    ) -> Result<Restarted, DeadReason> {
        loop {
            let (start, bound) = {
                let inner = self.inner_unpoisoned();
                let start = inner.starting.get(id);
                (
                    start.map(|s| (s.done.clone(), s.dead_restart)),
                    inner.sessions.get(id).cloned(),
                )
            };
            if let Some((start, restarted)) = start {
                match settled(start).await {
                    Ok(session) if restarted => return Ok(Restarted { session, restarted }),
                    // Not a rebuild of a dead session: see how it came up.
                    Ok(_) => continue,
                    Err(CreateError::Removed) => return Err(DeadReason::Gone),
                    Err(e) => return Err(DeadReason::Failed(e.to_string())),
                }
            }
            let Some(existing) = bound else {
                return Err(DeadReason::Gone);
            };
            if !existing.is_dead() {
                return Ok(Restarted {
                    session: existing,
                    restarted: false,
                });
            }
            let now = self.dead_now();
            // (Asked here: `admit` runs with the chat's lock held.)
            let came_up = existing.came_up_live();
            let folder_failed = existing.folder_failed();
            let mut refused = None;
            // Counted as the id is taken, so callers that share a rebuild
            // use one attempt between them.
            let admit = |inner: &mut Inner| {
                let attempts = match inner.dead_restart_attempts.get(id) {
                    Some((count, at)) if now - at < DEAD_RESTART_COOLDOWN_MS => *count,
                    _ => 0,
                };
                if passive && (attempts > 0 || !came_up) {
                    refused = Some(DeadReason::Skipped);
                } else if folder_failed {
                    // No CLI ran, so none keeps exiting: once the folder is
                    // back, the next message must get through (GF894).
                } else if attempts >= MAX_DEAD_RESTARTS {
                    refused = Some(DeadReason::MaxAttempts);
                } else {
                    let attempted = &mut inner.dead_restart_attempts;
                    note_dead_restart(attempted, id, attempts + 1, now);
                }
                refused.is_none()
            };
            let failed = |e: CreateError| DeadReason::Failed(e.to_string());
            let rebuilt = self.rebuild(
                &existing,
                existing.rebuild_options(),
                true,
                EndIf::Always,
                None,
                admit,
            );
            if let Some(start) = rebuilt.map_err(failed)? {
                let session = settled(start).await.map_err(|e| match e {
                    CreateError::Removed => DeadReason::Gone,
                    e => failed(e),
                })?;
                return Ok(Restarted {
                    session,
                    restarted: true,
                });
            }
            if let Some(reason) = refused {
                return Err(reason);
            }
        }
    }

    /// The session to send a message of the user's to: [`Self::restart_if_dead`],
    /// and after a turn in another program, one that knows it (GF1033). Our
    /// idle CLI is then started again on the transcript, which the TS doesn't
    /// do. While the other program still has the chat open, or something runs
    /// in our CLI, the session stays as it is and holds the message itself
    /// ([`Session::submit`]); `now` is the user's "Send now", which restarts
    /// over the other program but never ends what runs.
    pub async fn for_send(
        self: &Arc<Self>,
        id: &str,
        now: bool,
    ) -> Result<Arc<Session>, DeadReason> {
        loop {
            let live = self.restart_if_dead(id, false).await?;
            let s = live.session;
            if live.restarted || s.is_dead() {
                return Ok(s);
            }
            // The watcher may be late, or not run.
            let read = s.clone();
            crate::off_workers(move || read.resync()).await;
            if !s.waits_for_restart() {
                return Ok(s);
            }
            if s.has_running_work() {
                if !now {
                    s.explain_wait(Wait::Work);
                }
                return Ok(s);
            }
            self.look_elsewhere(vec![s.clone()]).await;
            if !now && s.is_open_elsewhere() {
                s.explain_wait(Wait::Open);
                return Ok(s);
            }
            let failed = |e: CreateError| DeadReason::Failed(e.to_string());
            let opts = s.rebuild_options();
            let rebuilt = self.rebuild(&s, opts, false, EndIf::Idle, None, |_| true);
            match rebuilt.map_err(failed)? {
                Some(start) => {
                    return settled(start).await.map_err(|e| match e {
                        CreateError::Removed => DeadReason::Gone,
                        e => failed(e),
                    });
                }
                // At work again: the message goes along, or queues.
                None if self.is_bound(&s) => return Ok(s),
                // Another message was first.
                None => {}
            }
        }
    }

    /// Tells `sessions` where else they are open (GF1034).
    async fn look_elsewhere(&self, sessions: Vec<Arc<Session>>) {
        crate::off_workers(move || {
            let ids = sessions.iter().map(|s| s.id.clone()).collect();
            let roots = crate::peer_source::default_roots();
            let mut open = crate::peer_source::sessions_open_elsewhere(&roots, &ids);
            for s in sessions {
                // Ours has a record there too.
                let own = s.cli_pid().map(i64::from);
                let found = open.remove(&s.id).unwrap_or_default();
                let other = found.into_iter().find(|i| Some(i.pid) != own);
                s.set_open_elsewhere(other.filter(|_| own.is_some()));
            }
        })
        .await;
    }

    fn schedule_reap_in(self: &Arc<Self>, inner: &mut Inner, session: &Arc<Session>) {
        cancel_reap_in(inner, &session.id);
        let me = Arc::downgrade(self);
        let of = Arc::downgrade(session);
        let window = self
            .reap_ms_override
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .unwrap_or_else(reap_ms);
        let t = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(window)).await;
            if let (Some(m), Some(s)) = (me.upgrade(), of.upgrade()) {
                m.reap(&s);
            }
        });
        inner.reap_timers.insert(session.id.clone(), t);
    }

    /// The idle window of `s` is over: close it, or give it another one.
    fn reap(self: &Arc<Self>, s: &Arc<Session>) {
        {
            let mut inner = self.inner_unpoisoned();
            if !is_bound(&inner, s) {
                return;
            }
            inner.reap_timers.remove(&s.id);
        }
        if s.subscriber_count() > 0 {
            return;
        }
        let keep = s.has_pending_user_prompts()
            // Likewise an armed `/loop` wake-up or session cron: its timer
            // lives in the CLI, so reaping would silently stop the loop
            // (CC 2.1.292). Re-checked every window.
            || s.has_armed_loops(crate::now_ms())
            // And a background agent, workflow or teammate still running in
            // the CLI: `/clear` leaves its session with no subscribers, and
            // reaping would kill it (CC 2.1.319). Shells don't count, and a
            // hung agent stops counting after a long silence.
            || s.has_live_background_agents();
        // A tab may have subscribed since the check above.
        if keep || !self.close(s, EndIf::Unwatched) {
            let mut inner = self.inner_unpoisoned();
            // (The watch: not the chat's own lock under the manager's.)
            if is_bound(&inner, s) && *s.subscriber_count_watch().borrow() == 0 {
                self.schedule_reap_in(&mut inner, s);
            }
        }
    }

    /// `getOrResumeSession(id)`.
    pub async fn get_or_resume(self: &Arc<Self>, id: &str) -> Option<Arc<Session>> {
        loop {
            match self.try_get_or_resume(id).await {
                // Its transcript was deleted or moved meanwhile: look again.
                Err(CreateError::Removed) => {}
                res => return res.ok(),
            }
        }
    }

    async fn try_get_or_resume(self: &Arc<Self>, id: &str) -> Result<Arc<Session>, CreateError> {
        // A session on its way comes with its own options, and one still
        // closing (or being deleted or moved) leaves the disk as the next
        // start must read it.
        let start = {
            let inner = self.inner_unpoisoned();
            inner.starting.get(id).map(|s| s.done.clone())
        };
        if let Some(start) = start {
            return match settled(start).await {
                Err(CreateError::Removed) => Err(CreateError::Removed),
                // A dead session whose rebuild failed is bound again.
                Err(e) => self.get(id).ok_or(e),
                ok => ok,
            };
        }
        self.wait_closed(id).await;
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
                    Ok(r) => Ok(r.session),
                    Err(DeadReason::Gone) => Err(CreateError::Removed),
                    Err(_) => Ok(s),
                };
            }
            return Ok(s);
        }
        let Some(home) = sessions_store::home_cwd(id) else {
            tracing::debug!(
                target: log::SESS_LOAD,
                id,
                "[sess-load] getOrResumeSession: no fileInfo/cwd — returning null"
            );
            return Err(CreateError::Start("session not found".into()));
        };
        // The TS resumes a worktree fork in the folder its transcript starts
        // in, which is the main checkout (GF498).
        let fork = crate::fork_worktrees::fork_home(id).map_err(CreateError::Start)?;
        let (cwd, source) = fork.unwrap_or_else(|| (home.clone(), None));
        tracing::debug!(target: log::SESS_LOAD, id, cwd = %cwd, "[sess-load] getOrResumeSession: resuming from disk");
        let (dir, customized) = (cwd.clone(), trusted_cwd::is_customization_cwd(&cwd));
        let sid = id.to_owned();
        let find = move || match customized {
            true => Ok(None),
            false => workspace_start::workspace_of(&dir, source.as_deref(), Some(&home))
                .map(|w| w.map(|w| workspace_start::one_of_folder(w, Some((&sid, &dir)), &[]))),
        };
        let found = crate::off_workers(find).await.map_err(CreateError::Start)?;
        let defaults = found.and_then(|w| w.defaults).unwrap_or_default();
        let mut opts = workspace_start::resume_options(id, &cwd, &defaults);
        let default_mode = opts.permission_mode.take();
        // Off the async workers: it reads the transcript.
        let (me, sid, dir) = (self.clone(), id.to_owned(), cwd.clone());
        let read = move || me.resume_permission_mode(&sid, &dir, default_mode);
        let permission_mode = crate::off_workers(read).await;
        // CC 2.1.334 parity — a reaped `/fork` keeps the agent it was branched
        // under (recorded by the fork route) instead of the workspace default.
        let agent = resume_agent(id, None, opts.agent.as_deref());
        if agent != opts.agent {
            opts.odd.agent = None;
        }
        opts.agent = agent;
        opts.permission_mode.clone_from(&permission_mode);
        let session = match self.create(opts).await {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!(target: log::SESS_LOAD, id, err = %e, "[sess-load] getOrResumeSession FAILED");
                return Err(e);
            }
        };
        if let Some(pm) = permission_mode
            && session.permission_mode() != pm
            && let Err(e) = session.try_set_permission_mode(&pm, false).await
        {
            tracing::debug!(target: log::SESS_LOAD, id, err = %e, "[sess-load] getOrResumeSession FAILED");
            return Err(CreateError::Start(e.to_string()));
        }
        Ok(session)
    }

    /// `resumePermissionMode` (CC 2.1.292 / 2.1.317 / 2.1.352): `plan` always
    /// survives a resume, and so does a mode the user picked that asks more
    /// than the workspace default (`fallback`); otherwise that applies.
    ///
    /// Where the chat's record can't be read, it is Manual, or a default that
    /// is narrower.
    pub fn resume_permission_mode(
        &self,
        id: &str,
        cwd: &str,
        fallback: Option<String>,
    ) -> Option<String> {
        let (was, picked) = match self.mode_now(id, cwd) {
            Ok(now) => now,
            Err(e) => {
                tracing::warn!(target: log::SESS_LOAD, id, err = %e, "the chat's permission mode can't be read: it asks");
                return match fallback.as_deref() {
                    Some("plan" | "dontAsk") => fallback,
                    _ => Some("default".into()),
                };
            }
        };
        let Some(was) = was else { return fallback };
        if was == "plan" {
            return Some(was);
        }
        // Picked Manual is also kept as such where that is the default.
        let manual = was == "default" && !narrower_default(fallback.as_deref());
        if picked && (manual || narrower(&was, fallback.as_deref())) {
            return Some(was);
        }
        fallback
    }

    /// The mode `id` is in or was last in, and whether the user picked it.
    /// `Err`: its record can't be read, and it isn't known to be in plan.
    fn mode_now(&self, id: &str, cwd: &str) -> anyhow::Result<(Option<String>, bool)> {
        let record = crate::sessions_db::try_session_state(cwd, id)
            .map(|state| read_permission_mode_record(&state));
        let picked = |mode: &str| {
            let record = record.as_ref().ok().and_then(Option::as_ref);
            record.is_some_and(|p| p.mode == mode && p.user_picked)
        };
        if let Some(s) = self.get(id) {
            let (mode, live_pick) = s.picked_mode();
            let picked = live_pick || picked(&mode);
            return Ok((Some(mode), picked));
        }
        let transcript = last_recorded_permission_mode_at(id, cwd);
        let persisted = match &record {
            Ok(p) => p.as_ref(),
            Err(_) if transcript.as_ref().is_some_and(|t| t.mode == "plan") => None,
            Err(e) => anyhow::bail!("{e}"),
        };
        let was = pick_recorded_permission_mode(transcript.as_ref(), persisted);
        let picked = was.as_deref().is_some_and(picked);
        Ok((was, picked))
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
    /// - else the source's current mode, limited to what a resume carries:
    ///   plan, or a mode the user picked (which the fork's resume compares
    ///   with the workspace default);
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
        let carried =
            source_cwd
                .filter(|c| !c.is_empty())
                .and_then(|c| match self.mode_now(source_id, &c) {
                    Ok((was, picked)) => was.filter(|m| picked || m == "plan"),
                    // Asks, as a resume of the source would.
                    Err(_) => Some("default".into()),
                });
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
        let Some(mode) = mode.filter(|m| narrower(m, Some("bypassPermissions"))) else {
            return;
        };
        // `Math.max(Date.now(), (stamp?.at ?? 0) + 1)`.
        let after = stamp.and_then(|t| t.at).unwrap_or(0.0) + 1.0;
        let at = (crate::now_ms() as f64).max(after) as i64;
        let _ = crate::sessions_db::merge_session_state(
            &fork_cwd,
            fork_id,
            crate::permission_mode_record::permission_mode_record(&mode, at, mode != "plan"),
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

/// Whether the workspace default asks more than Manual.
fn narrower_default(default: Option<&str>) -> bool {
    default.is_some_and(|d| narrower(d, Some("default")))
}

/// `lastRecordedPermissionMode` — last top-level `permissionMode` stamped in
/// the transcript a resume in `cwd` reads.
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
    let file = sessions_store::resumed_file(id, cwd)?;
    crate::transcript_cache::facts(&file)?.mode.clone()
}

/// `lastRecordedPermissionModeAt`'s pass over `file`, line by line: what the
/// facts kept beside a transcript's plan are tested against.
#[cfg(test)]
pub(crate) fn mode_in(file: &std::path::Path) -> Option<TranscriptMode> {
    let f = std::fs::File::open(file).ok()?;
    let mut last = None;
    // `jsonlLines(createReadStream(file, "utf8"))`: lossy UTF-8, `\n` only;
    // `JSON.parse` takes a lone surrogate escape.
    for line in crate::jsonl_lines::JsonlLines::new(f) {
        let Ok(line) = line else { return None };
        last = mode_of_line(&line).or(last);
    }
    last
}

/// The mode one transcript line records.
pub(crate) fn mode_of_line(line: &str) -> Option<TranscriptMode> {
    if !line.contains("\"permissionMode\"") {
        return None;
    }
    let entry = crate::transcript::read_line(line)?;
    if entry.get("isSidechain") == Some(&Value::Bool(true)) {
        return None;
    }
    let t = entry.get("type").and_then(Value::as_str);
    if t != Some("user") && t != Some("permission-mode") {
        return None;
    }
    let mode = entry.get("permissionMode").and_then(Value::as_str)?;
    // `typeof entry.timestamp === "string" ? Date.parse(…) : NaN`.
    let at = entry
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(crate::js_date::date_parse)
        .map(|ms| ms as f64);
    Some(TranscriptMode {
        mode: mode.to_owned(),
        at,
    })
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
    sessions_store::home_cwd(id)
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
    sessions_store::home_cwd(id)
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
pub(crate) struct LinkRow {
    pub parent: Option<String>,
    pub row_type: String,
    pub sidechain: bool,
    pub compact_summary: bool,
    /// Its place in the file: any measure that grows with it.
    pub pos: usize,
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
    let f = crate::read_meter::open(&target).ok()?;
    let mut rows: Vec<(String, LinkRow)> = Vec::new();
    for (pos, line) in crate::jsonl_lines::JsonlLines::new(f).enumerate() {
        let Ok(line) = line else { return None };
        if !line.contains("\"uuid\"") {
            continue;
        }
        let Some(entry) = crate::transcript::read_line(&line) else {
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
        let row = LinkRow {
            parent,
            row_type,
            sidechain,
            compact_summary,
            pos,
        };
        rows.push((uuid.to_owned(), row));
    }
    Some(TranscriptLinks::of(rows))
}

impl TranscriptLinks {
    /// The links of rows in file order: a uuid's last row, at the place of
    /// its first.
    pub(crate) fn of(all: Vec<(String, LinkRow)>) -> TranscriptLinks {
        let mut rows: HashMap<String, LinkRow> = HashMap::with_capacity(all.len());
        for (uuid, mut row) in all {
            row.pos = rows.get(&uuid).map_or(row.pos, |r| r.pos);
            rows.insert(uuid, row);
        }
        let first_turn_pos = rows
            .values()
            .filter(|r| !r.sidechain && (r.row_type == "user" || r.row_type == "assistant"))
            .map(|r| r.pos)
            .min()
            .unwrap_or(usize::MAX);
        TranscriptLinks {
            rows,
            first_turn_pos,
        }
    }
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

/// `transcriptHasMissingParent(file, firstLoadedUuid, projectsBase)`, read on
/// its own: what `transcript_index` answers from its one pass is checked
/// against it.
#[cfg(test)]
pub(crate) fn transcript_has_missing_parent(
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
        *mgr.reap_ms_override
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(window_ms);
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

#[cfg(test)]
mod busy_chat_tests {
    use super::*;
    use std::time::Instant;

    /// GF891: while one chat is held (a slow step under its lock), closing it
    /// doesn't hold up the others.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn closing_a_busy_chat_holds_up_no_other() {
        crate::session::tests::test_home();
        crate::session::tests::test_config_dir();
        let cwd = tempfile::tempdir().unwrap();
        let chat = |mgr: &Arc<SessionManager>| {
            let opts = SessionOptions {
                cwd: Some(cwd.path().display().to_string()),
                ..Default::default()
            };
            let s = Session::new(opts).unwrap();
            mgr.register(s.clone());
            s
        };
        for how in ["remove", "hold", "restart"] {
            let mgr = Arc::new(SessionManager::default());
            let (busy, other) = (chat(&mgr), chat(&mgr));
            let (held, is_held) = std::sync::mpsc::channel();
            let holder = {
                let busy = busy.clone();
                std::thread::spawn(move || {
                    let it = busy.try_ending().expect("nobody has it");
                    held.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(1500));
                    drop(it);
                })
            };
            is_held.recv().unwrap();
            let closer = {
                let (mgr, id) = (mgr.clone(), busy.id.clone());
                tokio::spawn(async move {
                    match how {
                        "remove" => mgr.remove(&id).await,
                        "hold" => drop(mgr.hold(&id).await),
                        _ => drop(mgr.restart_in_place(&id).await),
                    }
                })
            };
            tokio::time::sleep(Duration::from_millis(200)).await;
            let at = Instant::now();
            assert!(mgr.get(&other.id).is_some());
            assert!(
                at.elapsed() < Duration::from_millis(500),
                "{how}: {:?}",
                at.elapsed()
            );
            assert!(mgr.get(&busy.id).is_some(), "{how}: still there");
            holder.join().unwrap();
            closer.await.unwrap();
            assert!(busy.is_done(), "{how}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_chats_rebuilds_are_counted() {
        let mut kept = IndexMap::new();
        let tool = |n: u32| vec![format!("Edit {n}")];
        for n in 0..1000 {
            // One that goes on failing meanwhile keeps its count.
            if n % 400 == 0 {
                let dropped = note_recovery(&mut kept, "busy", &tool(n)).unwrap();
                assert_eq!(dropped.len() as u32, n / 400 + 1);
            } else if n % 100 == 0 {
                let busy = kept.shift_remove("busy").unwrap();
                kept.insert("busy".to_owned(), busy);
            }
            note_recovery(&mut kept, &format!("gone-{n}"), &tool(n));
        }
        assert_eq!(kept.len(), RECOVERIES_KEPT);
        assert_eq!(
            note_recovery(&mut kept, "busy", &tool(1)),
            None,
            "at the cap"
        );
        assert_eq!(kept["busy"].0, MAX_THINKING_RECOVERY_ATTEMPTS);
    }

    #[test]
    fn old_dead_restarts_are_forgotten() {
        let mut attempts = HashMap::new();
        for n in 0..50 {
            note_dead_restart(&mut attempts, &format!("old-{n}"), 1, 0);
        }
        note_dead_restart(&mut attempts, "recent", 2, 1);
        note_dead_restart(&mut attempts, "new", 1, DEAD_RESTART_COOLDOWN_MS);
        let mut left: Vec<_> = attempts.into_iter().collect();
        left.sort();
        let want = [("new", (1, DEAD_RESTART_COOLDOWN_MS)), ("recent", (2, 1))];
        assert_eq!(left, want.map(|(id, at)| (id.to_owned(), at)));
    }
}
