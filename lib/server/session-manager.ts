import { Session } from "./session";
import {
  acquireSessionLock,
  checkSessionLock,
  CLAIM_CHECK_MS,
  releaseSessionLock,
  SessionOwnedError,
  type LockIdentity,
} from "./session-locks";
import { queueReminder } from "./system-reminders";
import { buildReplayedTurnReminder } from "./thinking-replay-recovery";
import type { CreateSessionRequest, SessionOwner } from "@/lib/shared/events";

/**
 * How long a session is allowed to sit with zero SSE subscribers before
 * being reaped. Tuned to cover: page reloads (a few seconds), navigating
 * away to /git or /files and coming back (seconds), tab switching across
 * desktops, intentional "leave it running in the background" use, AND
 * extended idle windows where the user just hasn't gotten back to a tab
 * for a while.
 *
 * Bumped 2026-05-12 from 10min → 60min after the user reported that
 * clicking a stale tab still showed an empty chat (the resume-from-disk
 * path works, but mismatched buffer / subscribe timing meant they had
 * to refresh to see history). A longer reap window doesn't fix the root
 * cause but materially reduces how often a user hits it.
 *
 * Override at boot via CLAUDIUS_SESSION_IDLE_REAP_MS for tests / users
 * who want a tighter or looser policy.
 */
const DEFAULT_IDLE_REAP_MS = 60 * 60 * 1000;

function reapMs(): number {
  const raw = process.env.CLAUDIUS_SESSION_IDLE_REAP_MS;
  if (!raw) return DEFAULT_IDLE_REAP_MS;
  const n = Number(raw);
  if (!Number.isFinite(n) || n < 5_000) return DEFAULT_IDLE_REAP_MS;
  return n;
}

/**
 * Manages live SDK-backed Sessions. Exported (not just the singleton)
 * so unit tests can construct an isolated instance with stub sessions
 * — the singleton's `create()` would spawn a real SDK process, which
 * isn't viable in a unit context. The contract the reap logic depends
 * on (subscriber count, pending-prompt predicate, `end()`) is small
 * enough to satisfy with a hand-rolled stub; see
 * `tests/unit/session-manager.test.ts`.
 */
/** Consecutive dead-process restarts allowed without a successful turn. */
export const MAX_DEAD_RESTARTS = 3;
/**
 * The dead-restart budget refills after this long without an attempt, so a
 * session whose boot failure the user has since fixed (credentials, config)
 * can be restarted again without closing every tab first.
 */
export const DEAD_RESTART_COOLDOWN_MS = 5 * 60_000;

export type RestartIfDeadResult =
  | { ok: true; session: Session; restarted: boolean }
  | { ok: false; reason: "gone" | "max_attempts" | "failed" | "skipped"; error?: string };

/**
 * The JSON error + status a route answers when `restartIfDead` couldn't hand
 * back a live session, so the input, queue and loop-cancel routes all report
 * a dead SDK process the same way instead of answering `ok` for a message
 * that went nowhere.
 */
export function deadSessionResponse(
  res: Extract<RestartIfDeadResult, { ok: false }>,
): { error: string; status: number } {
  if (res.reason === "gone") return { error: "session not found", status: 404 };
  if (res.reason === "max_attempts") {
    return {
      error:
        "This session's process keeps exiting, so it wasn't restarted again. Check the error in the chat, or start a new session.",
      status: 503,
    };
  }
  return { error: `Couldn't restart the session: ${res.error ?? "unknown error"}`, status: 503 };
}

export class SessionManager {
  private sessions = new Map<string, Session>();
  /** Active reap timers keyed by session id. */
  private reapTimers = new Map<string, NodeJS.Timeout>();
  /** Unsubscribe handles for the per-session subscriber-count listeners. */
  private subscriberWatchers = new Map<string, () => void>();
  /**
   * Per-id count of *consecutive* auto-recovery attempts for the thinking-block
   * replay 400 (see `recoverInPlace`). Reset to zero by
   * `noteThinkingRecoverySuccess` whenever a turn completes successfully, so the
   * cap trips only on a tight re-poison loop (recover → instantly re-poison →
   * recover …) — NOT on cumulative recoveries spread across a long, productive
   * session, where each successful turn clears the budget.
   */
  private thinkingRecoveryAttempts = new Map<string, number>();
  /**
   * CC 2.1.349 parity — tool calls dropped by every consecutive recovery of a
   * session (cleared with the attempt counter). Each rewind cuts the previous
   * attempt — and the reminder that rode its prompt — out of the transcript,
   * so attempt 3 would otherwise not hear about attempt 1's edits.
   */
  private thinkingRecoveryDropped = new Map<string, string[]>();
  /**
   * Per-id count of consecutive dead-process restarts (see `restartIfDead`),
   * cleared by `noteThinkingRecoverySuccess` on any successful turn. Caps a
   * process that dies on boot (bad credentials, broken config) so every send
   * doesn't spawn another doomed child.
   */
  private deadRestartAttempts = new Map<string, { count: number; at: number }>();
  /** In-flight dead-process restarts, so concurrent sends share one rebuild. */
  private restarting = new Map<string, Promise<RestartIfDeadResult>>();
  /**
   * In-flight `create()` calls keyed by the session id being built, published
   * for the whole duration of `session.start()`.
   *
   * Returning to a workspace fires several `[id]`-keyed requests at once (the
   * SSE stream plus pollers like `/context` and `/todos`, all routed through
   * `getOrResumeSession`). Before this map existed, `create()` published the
   * Session into `this.sessions` *before* awaiting `start()`, so whichever
   * request lost the race got handed a session whose replay buffer was still
   * being filled from the JSONL — and `subscribe()` then replayed that PARTIAL
   * buffer. That's the "came back to my workspace and the chat is truncated /
   * empty, but `claude --resume` shows everything" bug: the transcript on disk
   * was always complete, playback just started too early. (Worse, two
   * simultaneous misses each ran `new Session()` and the second `sessions.set`
   * silently orphaned the first, leaving the SSE subscriber bound to a Session
   * nothing else would ever broadcast to.)
   *
   * Concurrent callers now await the SAME promise and every one of them gets a
   * fully-started session with a complete buffer.
   */
  private starting = new Map<string, Promise<Session>>();
  /**
   * U23a — who this manager's session locks name. Unset: this process
   * (`selfIdentity()`); unit tests give two managers on one HOME their own.
   */
  private readonly lockIdentity?: LockIdentity;
  /** The every-5 s re-check of this manager's locks (armed with a session). */
  private claimTimer: NodeJS.Timeout | null = null;

  constructor(opts: { lockIdentity?: LockIdentity } = {}) {
    this.lockIdentity = opts.lockIdentity;
  }

  /**
   * U23a — `opts.takeover` resumes a session another Claudius process owns
   * (its "Take over"); without it that resume throws `SessionOwnedError`, the
   * create route's 409. See `session-locks.ts`.
   */
  async create(opts: CreateSessionRequest = {}): Promise<Session> {
    // Idempotent resume: if the caller is resuming an id we already have
    // alive, return the existing Session rather than spawning a second SDK
    // query against the same JSONL (which would corrupt the transcript on
    // disk and orphan the prior subscribers).
    if (opts.resume) {
      const existing = this.sessions.get(opts.resume);
      if (existing) {
        // Re-binding cancels any pending reap. The new caller will subscribe
        // shortly, but until they do count is still 0 — clearing the timer
        // here gives them the full grace window again rather than completing
        // the prior one mid-bind.
        this.cancelReap(opts.resume);
        return existing;
      }
      // Rebuild already under way for this id — join it instead of starting a
      // second one. See the `starting` doc comment.
      const inFlight = this.starting.get(opts.resume);
      if (inFlight) return inFlight;
    }
    const session = new Session(opts);
    // U23a — own the session before its CLI spawns: a second `--resume` of a
    // transcript another process is writing would append to it.
    const lock = acquireSessionLock(session.id, {
      takeover: opts.takeover === true,
      self: this.lockIdentity,
    });
    if (!lock.ok) throw new SessionOwnedError(lock.owner);

    // Publish the in-flight promise BEFORE the first await so a concurrent
    // `create()` for the same id can't slip past the check above.
    const startPromise = (async () => {
      // Await start() so historical messages are buffered before the session
      // becomes reachable. The client's SSE subscribe then replays the full
      // transcript on bind, instead of catching only events that arrive after
      // connect — or, worse, a half-replayed buffer.
      await session.start();

      // Only now is the session safe to hand out via `get()`.
      this.register(session);
      return session;
    })();

    this.starting.set(session.id, startPromise);
    try {
      return await startPromise;
    } catch (err) {
      // start() failed, so the session was never registered and nothing will
      // ever call `remove()` on it. Tear down whatever the SDK managed to
      // spawn rather than leaking the child process, then surface the error.
      await session.end().catch(() => {});
      releaseSessionLock(session.id, this.lockIdentity);
      throw err;
    } finally {
      this.starting.delete(session.id);
    }
  }

  /**
   * Publish a started session in the map and wire its idle reaping: when
   * subscribers drop to 0, `end()` is scheduled after the grace window and new
   * subscribers cancel the timer. Shared by `create()` and the failed-restart
   * path of `restartIfDead`.
   */
  private register(session: Session): void {
    this.sessions.set(session.id, session);
    session.setClaimCheck(() => this.checkClaim(session));
    this.armClaimTimer();
    const unsubscribe = session.onSubscriberCountChange((count) => {
      this.handleSubscriberCount(session.id, count);
    });
    this.subscriberWatchers.set(session.id, unsubscribe);

    // Sessions are created with 0 subscribers; the client's POST → SSE
    // round-trip happens in milliseconds. Arm the initial timer so a session
    // that's created and then immediately abandoned (e.g. POST succeeds, the
    // browser tab is closed before the SSE opens) doesn't leak the SDK
    // process forever.
    this.scheduleReap(session.id);
  }

  get(id: string): Session | undefined {
    return this.sessions.get(id);
  }

  list(): Session[] {
    return [...this.sessions.values()];
  }

  /**
   * Live sessions whose working directory matches `cwd`. Used to push
   * filesystem changes (e.g. an edited `.claude/agents/*.md`) into the
   * running SDK via `reloadPlugins()` so the change takes effect without a
   * session restart.
   */
  sessionsByCwd(cwd: string): Session[] {
    return [...this.sessions.values()].filter((s) => s.cwd === cwd);
  }

  /**
   * Best-effort: ask every live session in `cwd` to reload plugins (which
   * re-reads commands/agents/skills/MCP from disk) so a just-saved
   * `.claude/agents/*.md` edit takes effect without a restart. Per-session
   * failures are swallowed — a reaped or not-yet-started session shouldn't
   * fail the caller's write. Returns the number of sessions asked to reload.
   */
  async reloadForCwd(cwd: string): Promise<number> {
    const targets = this.sessionsByCwd(cwd);
    await Promise.all(targets.map((s) => s.reloadPlugins().catch(() => undefined)));
    return targets.length;
  }

  async remove(id: string): Promise<void> {
    const session = this.sessions.get(id);
    if (!session) return;
    this.cancelReap(id);
    const unsub = this.subscriberWatchers.get(id);
    // The `typeof` guard satisfies CodeQL's js/unvalidated-dynamic-method-call
    // (the function came from a Map lookup keyed by user input) and is a
    // belt-and-braces check that the watcher slot wasn't somehow overwritten
    // with a non-callable.
    if (typeof unsub === "function") {
      unsub();
      this.subscriberWatchers.delete(id);
    }
    await session.end();
    this.sessions.delete(id);
    // U23a — a lock another process took over stays theirs.
    releaseSessionLock(id, this.lockIdentity);
  }

  /**
   * U23a — re-read a live session's lock: null while this process still owns
   * it. When another process has taken it over, the session announces
   * `claim_lost` to its tabs and is closed (its CLI with it), and the new
   * owner is returned. Runs before each `sendInput` and every 5 s.
   */
  checkClaim(session: Session): SessionOwner | null {
    const lost = session.lostClaim();
    if (lost) return lost;
    if (this.sessions.get(session.id) !== session) return null;
    const owner = checkSessionLock(session.id, this.lockIdentity);
    if (!owner) return null;
    session.announceClaimLost(owner);
    void this.remove(session.id).catch(() => {});
    return owner;
  }

  private armClaimTimer(): void {
    if (this.claimTimer) return;
    this.claimTimer = setInterval(() => {
      for (const s of [...this.sessions.values()]) this.checkClaim(s);
      if (this.sessions.size === 0 && this.claimTimer) {
        clearInterval(this.claimTimer);
        this.claimTimer = null;
      }
    }, CLAIM_CHECK_MS);
    // Don't keep the event loop alive solely for this timer.
    this.claimTimer.unref?.();
  }

  /**
   * Rebuild a session wedged by the thinking-block replay 400 (see
   * `lib/server/thinking-replay-recovery.ts`). Ends the live session and
   * recreates it under the SAME id, resumed and truncated to `resumeAt` so the
   * poisoned turn is dropped, then re-sends `replayPrompt` to re-drive it.
   * Reusing the proven resume path (`create({ resume, resumeSessionAt })`)
   * keeps the id stable, so open browser tabs keep their URL and simply
   * reconnect over SSE. Capped at 3 *consecutive* attempts (reset by
   * `noteThinkingRecoverySuccess` on any successful turn) so a turn that
   * re-poisons on replay surfaces instead of looping, while a session that
   * recovers and keeps working can recover again later. Called by
   * `Session.runThinkingReplayRecovery`.
   */
  async recoverInPlace(
    id: string,
    opts: { resumeAt: string; replayPrompt: string; droppedToolUses?: string[] },
  ): Promise<{ ok: true } | { ok: false; reason: "gone" | "max_attempts" }> {
    const existing = this.sessions.get(id);
    if (!existing) return { ok: false, reason: "gone" };
    const attempts = this.thinkingRecoveryAttempts.get(id) ?? 0;
    if (attempts >= 3) return { ok: false, reason: "max_attempts" };
    this.thinkingRecoveryAttempts.set(id, attempts + 1);
    const dropped = [
      ...new Set([...(this.thinkingRecoveryDropped.get(id) ?? []), ...(opts.droppedToolUses ?? [])]),
    ];
    this.thinkingRecoveryDropped.set(id, dropped);

    // Snapshot the create options BEFORE teardown, then end + recreate under
    // the same id resumed at the safe boundary.
    const carry = existing.getRebuildOpts();
    await this.remove(id);
    const session = await this.create({
      ...carry,
      resume: id,
      resumeSessionAt: opts.resumeAt,
    });
    // CC 2.1.349 parity: the dropped turn's tool calls already ran, but the
    // rewind hides them from the transcript. Queue the "may have run already"
    // note on the NEW instance (the reminder queue is keyed by instance, so
    // queueing on `existing` would be lost) — sendInput drains it onto the
    // re-sent prompt's queued content only, never the visible echo.
    const reminder = buildReplayedTurnReminder(dropped);
    if (reminder) queueReminder(session, "replayed-turn", reminder);
    // Re-drive the dropped turn. sendInput enqueues the prompt; the rebuilt
    // query consumes it once it finishes replaying the truncated history.
    session.sendInput(opts.replayPrompt);
    return { ok: true };
  }

  /**
   * Tear down and respawn a session under the SAME id, resumed from its own
   * transcript, with no truncation and no replayed prompt.
   *
   * Exists for the account-switcher escape hatch (`POST /api/sessions/[id]/account`):
   * the SDK reads credentials once, when `query()` is constructed, and exposes
   * no control-channel to swap them afterwards — so re-pointing a live session
   * at a different account is *only* possible by rebuilding the query. Reuses
   * the same `create({ resume })` path as `recoverInPlace`, which means the id
   * is stable and open browser tabs just reconnect over SSE rather than
   * navigating.
   *
   * Distinct from `recoverInPlace`: no `resumeSessionAt` (we're not dropping a
   * poisoned turn, so the full history replays) and no `replayPrompt` (nothing
   * needs re-driving — the user is mid-thought, not mid-turn). Also not capped
   * by the thinking-recovery attempt budget, which guards a failure loop this
   * path can't enter: it's user-initiated, one click at a time.
   *
   * Returns `{ ok: false, reason: "gone" }` when the id isn't live — the
   * caller should treat that as "nothing to restart", since a reaped session
   * will pick up the new pin on its next natural resume anyway.
   */
  /**
   * Tell every live session to re-evaluate whether it's still on the
   * globally-active account, after the user switched accounts.
   *
   * No session's credential changes — that's the point of pinning (see
   * `Session.resolveAccountProfile`). This only refreshes the *standing* each
   * session reports, so open tabs can warn "this conversation is on the
   * previous account" at the moment of the switch instead of an hour later
   * when the idle reaper finally recycles them.
   *
   * Best-effort per session: one failed recompute must not block the account
   * switch itself, which has already been written to disk by the time we're
   * called. Returns the number of sessions notified.
   */
  async notifyActiveAccountChanged(): Promise<number> {
    const targets = [...this.sessions.values()];
    await Promise.all(targets.map((s) => s.refreshAccountDrift().catch(() => undefined)));
    return targets.length;
  }

  async restartInPlace(id: string): Promise<{ ok: true } | { ok: false; reason: "gone" }> {
    const existing = this.sessions.get(id);
    if (!existing) return { ok: false, reason: "gone" };
    // Snapshot create options BEFORE teardown — `remove()` drops the instance.
    const carry = existing.getRebuildOpts();
    await this.remove(id);
    await this.create({ ...carry, resume: id });
    return { ok: true };
  }

  /**
   * Clear the consecutive-recovery budget for a session after it completes a
   * turn successfully. Called from `Session.consume()` on a `result` with
   * subtype `"success"`. This is what lets a long-lived session recover from
   * the thinking-block 400 any number of times across its life, while still
   * capping a tight recover→re-poison loop (where no successful turn ever
   * lands to reset the count). No-op if the id has no pending count.
   */
  noteThinkingRecoverySuccess(id: string): void {
    this.thinkingRecoveryAttempts.delete(id);
    this.thinkingRecoveryDropped.delete(id);
    // A turn completed, so the process is healthy again — reset the
    // dead-restart budget too (see `restartIfDead`).
    this.deadRestartAttempts.delete(id);
  }

  /**
   * CC 2.1.311 parity — "Fixed a background session that crashed between
   * turns not being restarted while it was attached, pinned, or had a
   * scheduled task or wake-up set".
   *
   * When a session's SDK process ends on its own (`Session.isDead()`), the
   * Session stays in the map with `done` set and `sendInput` silently drops
   * every message. This rebuilds it under the SAME id, resumed from its own
   * transcript (the `restartInPlace` path), then closes the old instance's
   * SSE streams so open tabs reconnect to the new one. The new session's
   * `start()` drains anything left in the persisted queue (CC 2.1.316 —
   * except rows the user stopped behind, which stay queued).
   *
   * Returns the live session unchanged when it isn't dead, and `gone` when
   * the id isn't live. Concurrent callers share one rebuild. Capped at
   * `MAX_DEAD_RESTARTS` consecutive restarts without a successful turn, so a
   * process that dies on boot surfaces instead of respawning on every send;
   * the budget refills after `DEAD_RESTART_COOLDOWN_MS` without an attempt.
   *
   * `passive` callers (stream connect, background pollers — not a user
   * action) only get the first attempt, and only for a session whose process
   * came up live (`Session.cameUpLive`): a poll every few seconds must not
   * burn the whole budget before the user has sent anything, and a process
   * that dies on boot would only die again — while the rebuild unbinds the
   * id and replaces the instance under its open tabs. They get `skipped`
   * instead and keep using the dead instance read-only.
   *
   * Write routes should call this unconditionally rather than gating on
   * `get(id)?.isDead()`: while a rebuild is under way the id is briefly
   * unbound, and only this method joins the in-flight rebuild.
   */
  async restartIfDead(id: string, opts?: { passive?: boolean }): Promise<RestartIfDeadResult> {
    const inFlight = this.restarting.get(id);
    if (inFlight) return inFlight;
    const existing = this.sessions.get(id);
    if (!existing) return { ok: false, reason: "gone" };
    if (!existing.isDead()) return { ok: true, session: existing, restarted: false };
    const now = Date.now();
    const prior = this.deadRestartAttempts.get(id);
    const attempts = prior && now - prior.at < DEAD_RESTART_COOLDOWN_MS ? prior.count : 0;
    if (opts?.passive && (attempts > 0 || !existing.cameUpLive())) return { ok: false, reason: "skipped" };
    if (attempts >= MAX_DEAD_RESTARTS) return { ok: false, reason: "max_attempts" };
    this.deadRestartAttempts.set(id, { count: attempts + 1, at: now });

    const run = (async (): Promise<RestartIfDeadResult> => {
      const carry = existing.getRebuildOpts();
      await this.remove(id);
      try {
        const session = await this.create({ ...carry, resume: id });
        // The old instance is finished: let its tabs reconnect and bind to
        // the new session.
        existing.closeStreams();
        return { ok: true, session, restarted: true };
      } catch (err) {
        // The rebuild failed (e.g. the process dies on boot). Keep the dead
        // instance bound — `remove()` dropped it, but read-only routes and
        // its still-attached streams need something to talk to, and the input
        // route reports the failure from `isDead()`. Its streams stay open
        // (closing them would just reconnect into another doomed restart).
        if (!this.sessions.has(id)) this.register(existing);
        return { ok: false, reason: "failed", error: err instanceof Error ? err.message : String(err) };
      }
    })();
    this.restarting.set(id, run);
    try {
      return await run;
    } finally {
      this.restarting.delete(id);
    }
  }

  private handleSubscriberCount(id: string, count: number): void {
    if (count > 0) {
      this.cancelReap(id);
    } else {
      this.scheduleReap(id);
    }
  }

  private scheduleReap(id: string): void {
    this.cancelReap(id);
    const t = setTimeout(() => {
      this.reapTimers.delete(id);
      const s = this.sessions.get(id);
      // Refuse to reap if a new subscriber raced in between scheduling and
      // firing — defensive belt to the cancel/clear above.
      if (!s || s.subscriberCount() > 0) return;
      // Don't reap a session that's blocked on a user-facing prompt
      // (AskUserQuestion form, permission decision, plan approval). End()
      // would abort the SDK's `canUseTool` promise and write an errored
      // tool_result to disk — leaving the question unanswerable next time
      // the user returns. Park the session and re-arm the timer instead,
      // so we'll check again after another idle window: if the prompt is
      // eventually answered (or the user reattaches and ack-flips it via
      // SSE), the next subscriber drop kicks us back into the normal reap
      // path. `turnInFlight` alone is NOT covered here on purpose — a
      // runaway Bash without a watcher should still be reapable.
      if (s.hasPendingUserPrompts()) {
        this.scheduleReap(id);
        return;
      }
      // Likewise a session with an armed `/loop` wake-up or session cron:
      // the timer lives in the SDK process, so reaping it would silently
      // stop the loop (CC 2.1.292 parity). Re-checked every window, and
      // only a loop that will still fire counts — see `loop-keepalive.ts`.
      if (s.hasArmedLoops()) {
        this.scheduleReap(id);
        return;
      }
      // CC 2.1.319 parity — "Fixed /clear killing running commands of
      // background agents, teammates and workflows that keep running".
      // `/clear` leaves the old session subscriber-less; reaping it would
      // end its SDK process and every background agent still working in
      // it. Re-checked each window; shells don't count, and a hung agent
      // stops counting after a long silence (`background-agent-keepalive.ts`).
      if (s.hasLiveBackgroundAgents()) {
        this.scheduleReap(id);
        return;
      }
      void this.remove(id).catch(() => {});
    }, reapMs());
    // Don't keep the event loop alive solely for this timer.
    t.unref?.();
    this.reapTimers.set(id, t);
  }

  private cancelReap(id: string): void {
    const t = this.reapTimers.get(id);
    if (!t) return;
    clearTimeout(t);
    this.reapTimers.delete(id);
  }
}

declare global {
  var __claudiusSessionManager: SessionManager | undefined;
}

// Singleton across hot reloads in dev.
export const sessionManager: SessionManager =
  globalThis.__claudiusSessionManager ?? (globalThis.__claudiusSessionManager = new SessionManager());
