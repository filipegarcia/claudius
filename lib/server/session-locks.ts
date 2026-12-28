import { execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { homedir, hostname } from "node:os";
import { resolve, sep } from "node:path";
import type { SessionOwner } from "@/lib/shared/events";

/**
 * U23a — a per-session owner lock, shared by every Claudius process on this
 * HOME (the desktop app's server, the Rust server, the native app's engine).
 *
 * Two processes resuming one session each run `claude --resume` on the same
 * transcript: the second CLI appends to the file the first is writing (U23:
 * the native app resumed the desktop app's live session on launch and wrote
 * "didn't finish" task notifications into it). So the session manager takes
 * `~/.claude/.claudius/session-locks/<id>.json` before it spawns a session's
 * CLI and drops it when the session closes or the process exits.
 *
 * The lock is `{pid, pidStartedAt, host, takenAt}`, written atomically (temp
 * file + rename). It's stale, and taken over silently, when its pid is dead
 * or that pid's start time isn't the one recorded (the pid was reused). A
 * live owner's lock refuses the resume (`SessionOwnedError`, the create
 * route's 409) unless the request takes over, which rewrites it; the old
 * owner notices on its next check (before each send and every 5 s) and
 * closes its CLI.
 *
 * Same file, same JSON and the same start-time probe in the Rust port
 * (`claudius_core::session_locks`).
 */

/** The create route's 409 `error`, and `SessionOwnedError`'s message. */
export const SESSION_OWNED_ERROR = "session owned by another process";

/** How often an owner re-reads its locks. */
export const CLAIM_CHECK_MS = 5_000;

export type SessionLock = {
  pid: number;
  /** Epoch ms the pid started, as `ps -o lstart=` reports it (null: unknown). */
  pidStartedAt: number | null;
  host: string;
  takenAt: number;
};

/** Who a process is, as its locks record it. */
export type LockIdentity = Pick<SessionLock, "pid" | "pidStartedAt" | "host">;

export class SessionOwnedError extends Error {
  readonly owner: SessionOwner;
  constructor(owner: SessionOwner) {
    super(SESSION_OWNED_ERROR);
    this.name = "SessionOwnedError";
    this.owner = owner;
  }
}

/** `~/.claude/.claudius/session-locks`, resolved per call (tests move HOME). */
export function sessionLocksDir(): string {
  return resolve(homedir(), ".claude", ".claudius", "session-locks");
}

const SESSION_ID_RE = /^[\w-]+$/;

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/**
 * `ps -o lstart=` as printed under `TZ=UTC LC_ALL=C` ("Sat Dec 26 22:55:01
 * 2026") in epoch ms, or null when it isn't that shape.
 */
export function parseLstart(text: string): number | null {
  const parts = text.trim().split(/\s+/);
  if (parts.length !== 5) return null;
  const [, mon, day, time, year] = parts;
  const month = MONTHS.indexOf(mon);
  const hms = time.split(":");
  const nums = [day, year, ...hms];
  if (month < 0 || hms.length !== 3 || !nums.every((n) => /^\d+$/.test(n))) return null;
  const ms = Date.UTC(Number(year), month, Number(day), Number(hms[0]), Number(hms[1]), Number(hms[2]));
  return Number.isFinite(ms) ? ms : null;
}

/** When `pid` started (epoch ms, 1 s resolution), or null when `ps` can't say. */
export function pidStartTime(pid: number): number | null {
  if (process.platform === "win32" || !Number.isSafeInteger(pid) || pid <= 0) return null;
  try {
    const out = execFileSync("ps", ["-o", "lstart=", "-p", String(pid)], {
      encoding: "utf8",
      env: { ...process.env, TZ: "UTC", LC_ALL: "C" },
      stdio: ["ignore", "pipe", "ignore"],
      timeout: 2_000,
    });
    return parseLstart(out);
  } catch {
    // No such pid (ps exits 1), or no `ps` at all.
    return null;
  }
}

/** True when a process with this pid exists (signal 0 only probes). */
function pidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    // EPERM: it exists but belongs to another user — still alive.
    return (err as NodeJS.ErrnoException).code === "EPERM";
  }
}

let selfStartedAt: number | null | undefined;

/** This process, as its locks record it (its start time read once). */
export function selfIdentity(): LockIdentity {
  if (selfStartedAt === undefined) selfStartedAt = pidStartTime(process.pid);
  return { pid: process.pid, pidStartedAt: selfStartedAt, host: hostname() };
}

/**
 * The same process: its pid and start time. The host only counts when the
 * start time is unknown: macOS renames the host as networks change, and an
 * owner that no longer knew its own lock would close its live sessions.
 */
export function sameIdentity(a: LockIdentity, b: LockIdentity): boolean {
  if (a.pid !== b.pid || a.pidStartedAt !== b.pidStartedAt) return false;
  return a.pidStartedAt !== null || a.host === b.host;
}

/** What the 409 and `claim_lost` say about an owner. */
export function ownerOf(lock: SessionLock): SessionOwner {
  return { pid: lock.pid, host: lock.host, takenAt: lock.takenAt };
}

/**
 * Whether `lock`'s owner is gone: its pid is dead, or now belongs to a process
 * that started at another time. A lock from another host can't be probed, so
 * it never reads stale.
 */
export function isStaleLock(lock: SessionLock): boolean {
  if (lock.host !== hostname()) return false;
  if (!pidAlive(lock.pid)) return true;
  if (lock.pidStartedAt === null) return false;
  const started = pidStartTime(lock.pid);
  return started !== null && started !== lock.pidStartedAt;
}

function parseLock(text: string): SessionLock | null {
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return null;
  }
  if (!v || typeof v !== "object" || Array.isArray(v)) return null;
  const o = v as Record<string, unknown>;
  const { pid, pidStartedAt, host, takenAt } = o;
  if (typeof pid !== "number" || !Number.isSafeInteger(pid) || pid <= 0) return null;
  if (pidStartedAt !== null && typeof pidStartedAt !== "number") return null;
  if (typeof host !== "string" || typeof takenAt !== "number") return null;
  return { pid, pidStartedAt, host, takenAt };
}

/** `<id>`'s lock, or null when there's none (or it isn't one). */
export function readSessionLock(id: string): SessionLock | null {
  if (!SESSION_ID_RE.test(id)) return null;
  const base = sessionLocksDir();
  const file = resolve(base, `${id}.json`);
  if (!file.startsWith(base + sep)) return null;
  try {
    return parseLock(readFileSync(file, "utf8"));
  } catch {
    return null;
  }
}

/** Write `<id>`'s lock: a temp file renamed over it. Best effort. */
function writeSessionLock(id: string, lock: SessionLock): boolean {
  if (!SESSION_ID_RE.test(id)) return false;
  const base = sessionLocksDir();
  const file = resolve(base, `${id}.json`);
  if (!file.startsWith(base + sep)) return false;
  const tmp = `${file}.${process.pid}.${randomBytes(4).toString("hex")}.tmp`;
  try {
    mkdirSync(base, { recursive: true });
    writeFileSync(tmp, `${JSON.stringify(lock, null, 2)}\n`, "utf8");
    renameSync(tmp, file);
    return true;
  } catch {
    try {
      unlinkSync(tmp);
    } catch {
      // never written
    }
    return false;
  }
}

let lastTakenAt = 0;
/** `Date.now()`, strictly increasing within the process. */
function nextTakenAt(): number {
  lastTakenAt = Math.max(Date.now(), lastTakenAt + 1);
  return lastTakenAt;
}

/** Locks this process wrote and still holds, for the exit hook. */
const held = new Map<string, LockIdentity>();
let exitHooked = false;

function hookExit(): void {
  if (exitHooked) return;
  exitHooked = true;
  process.once("exit", () => {
    for (const [id, who] of [...held]) releaseSessionLock(id, who);
  });
}

export type AcquireResult = { ok: true; lock: SessionLock } | { ok: false; owner: SessionOwner };

/**
 * Take `<id>`'s lock for `self`: free, stale or already `self`'s, or held by
 * a live owner and `takeover` is set. Otherwise the owner. A lock that can't
 * be written doesn't stop the session (the check re-takes it later).
 */
export function acquireSessionLock(
  id: string,
  opts: { takeover?: boolean; self?: LockIdentity } = {},
): AcquireResult {
  const self = opts.self ?? selfIdentity();
  const current = readSessionLock(id);
  if (current && !opts.takeover && !sameIdentity(current, self) && !isStaleLock(current)) {
    return { ok: false, owner: ownerOf(current) };
  }
  const lock: SessionLock = { ...pickIdentity(self), takenAt: nextTakenAt() };
  if (writeSessionLock(id, lock)) {
    held.set(id, self);
    hookExit();
  }
  return { ok: true, lock };
}

function pickIdentity(who: LockIdentity): LockIdentity {
  return { pid: who.pid, pidStartedAt: who.pidStartedAt, host: who.host };
}

/**
 * An owner's re-check: null while `<id>`'s lock is still `self`'s (a missing
 * one is taken back), else the process that took it over.
 */
export function checkSessionLock(id: string, self: LockIdentity = selfIdentity()): SessionOwner | null {
  const current = readSessionLock(id);
  if (!current) {
    const got = acquireSessionLock(id, { self });
    return got.ok ? null : got.owner;
  }
  return sameIdentity(current, self) ? null : ownerOf(current);
}

/** Drop `<id>`'s lock if it's still `self`'s (a taker's lock stays). */
export function releaseSessionLock(id: string, self: LockIdentity = selfIdentity()): void {
  const mine = held.get(id);
  if (mine && sameIdentity(mine, self)) held.delete(id);
  const current = readSessionLock(id);
  if (!current || !sameIdentity(current, self)) return;
  const base = sessionLocksDir();
  const file = resolve(base, `${id}.json`);
  if (!file.startsWith(base + sep)) return;
  try {
    unlinkSync(file);
  } catch {
    // already gone
  }
}
