import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { hostname } from "node:os";
import { join } from "node:path";
import {
  holderAlive,
  linkRecord,
  parseHolder,
  pidAlive,
  psStartMs,
  selfStartedAt,
  takeOver,
  type LockHolder,
} from "../scheduler-lock";

/**
 * One updater per checkout (GF401). Several processes can serve one checkout
 * (the default daemon runs Next and the Rust front door side by side), and
 * each has only an in-process guard. So a check or an apply first takes
 * `<root>/.claudius/updater/updater.lock`, the same way `scheduler.lock` is
 * taken: `{pid, startedAt, host, run}`, hard-linked into place, taken over
 * when its process is dead. The Rust port (`claudius_core::updater::lock`)
 * reads and writes the same files.
 *
 * - Within a process the lock is counted: an apply runs its own check, and a
 *   manual check may overlap an apply, as before.
 * - While another process holds it, a request waits and gets that run's
 *   result (`check.json` / `apply.json` next to the lock), as a second
 *   request in one process joins the first. A run that ends without one (its
 *   process died, or it only checked and this is an apply) makes the request
 *   take the lock and run.
 * - A restart keeps it: `restartingAt` goes into the record just before the
 *   restarter starts, and the lock then outlives its process, for everything
 *   that was running at that moment and for at most RESTART_MS. The restarted
 *   server started later, so it just takes the lock over.
 *
 * Where the lock can't be written, updates run with the in-process guards
 * only. The folder ignores itself in git, so the lock never makes the tree
 * dirty or ends up in the updater's stash.
 */

export const LOCK_FILE = "updater.lock";
export const TAKEOVER_DIR = "updater.lock.takeover";
/** How long a restart may hold the lock after its process is gone. */
export const RESTART_MS = 5 * 60_000;
/** How often a waiting request looks again. */
export const POLL_MS = 250;
/** How long a holder found alive is believed before `ps` is asked again. */
const RECHECK_MS = 5_000;

export type LockKind = "check" | "apply";
type LockRecord = LockHolder & { run: string; restartingAt?: number };
type Result = { value: unknown } | { error: string };
/** This process's hold. `record` is null when the lock can't be written. */
type Lease = { depth: number; record: LockRecord | null; text: string };

declare global {
  // On globalThis: Next bundles instrumentation and the routes apart, each
  // with its own copy of this module.
  var __claudiusUpdaterLeases: Map<string, Lease> | undefined;
  var __claudiusUpdaterStartedAt: number | undefined;
}

function leases(): Map<string, Lease> {
  return (globalThis.__claudiusUpdaterLeases ??= new Map());
}

/** Our start as other processes read it: `process.uptime()` can drift from it over a sleep. */
function ownStart(): number {
  return (globalThis.__claudiusUpdaterStartedAt ??= psStartMs(process.pid) ?? selfStartedAt());
}

export function lockDir(root: string): string {
  return join(root, ".claudius", "updater");
}

const textOf = (r: LockRecord) => `${JSON.stringify(r)}\n`;

function parseRecord(text: string): LockRecord | null {
  const holder = parseHolder(text);
  if (!holder) return null;
  const v = JSON.parse(text) as Partial<LockRecord>;
  return {
    ...holder,
    run: typeof v.run === "string" ? v.run : "",
    ...(typeof v.restartingAt === "number" ? { restartingAt: v.restartingAt } : {}),
  };
}

/** Whole or not at all: a temp file, renamed into place. */
function replaceFile(dir: string, name: string, text: string): boolean {
  const tmp = join(dir, `${name}.${process.pid}.${randomUUID()}.tmp`);
  try {
    writeFileSync(tmp, text);
    renameSync(tmp, join(dir, name));
    return true;
  } catch {
    removeFile(tmp);
    return false;
  }
}

function removeFile(path: string): void {
  try {
    unlinkSync(path);
  } catch {
    // already gone
  }
}

/** The last holder found alive, so a wait doesn't run `ps` on every look. */
type Seen = { text: string; at: number };

/** Whether `r` (the lock's text `text`) still keeps this process out. */
function blocks(r: LockRecord, text: string, seen: Seen): boolean {
  if (r.restartingAt !== undefined && ownStart() <= r.restartingAt) {
    if (Math.abs(Date.now() - r.restartingAt) < RESTART_MS) return true;
  }
  // Our pid without a lease of ours: left by a dead process, or by us.
  if (r.pid === process.pid) return false;
  if (text === seen.text && Math.abs(Date.now() - seen.at) < RECHECK_MS) return pidAlive(r.pid);
  if (!holderAlive(r)) return false;
  seen.text = text;
  seen.at = Date.now();
  return true;
}

/** The lock (null: it can't be written), or who has it (`run` null: someone is taking it over). */
function tryTake(root: string, seen: Seen): { record: LockRecord | null } | { run: string | null } {
  const dir = lockDir(root);
  if (!existsSync(root)) return { record: null };
  try {
    mkdirSync(dir, { recursive: true });
    const ignore = join(dir, ".gitignore");
    if (!existsSync(ignore)) writeFileSync(ignore, "*\n");
  } catch {
    return { record: null };
  }
  const record = { pid: process.pid, startedAt: ownStart(), host: hostname(), run: randomUUID() };
  // Three rounds: a stale lock removed in one is raced for in the next.
  for (let round = 0; round < 3; round++) {
    const linked = linkRecord(dir, LOCK_FILE, textOf(record));
    if (linked === null) return { record: null };
    if (linked) return { record };
    let text: string;
    try {
      text = readFileSync(join(dir, LOCK_FILE), "utf8");
    } catch {
      continue; // gone between the link and the read: race again
    }
    const other = parseRecord(text);
    if (other && blocks(other, text, seen)) return { run: other.run };
    if (!takeOver(dir, LOCK_FILE, TAKEOVER_DIR, text)) break;
  }
  return { run: null };
}

function readResult(root: string, kind: LockKind, run: string): Result | null {
  try {
    const v = JSON.parse(readFileSync(join(lockDir(root), `${kind}.json`), "utf8")) as {
      run?: unknown;
      value?: unknown;
      error?: unknown;
    };
    if (v.run !== run) return null;
    if (typeof v.error === "string") return { error: v.error };
    return v.value === undefined ? null : { value: v.value };
  } catch {
    return null;
  }
}

function publish(root: string, kind: LockKind, result: Result): void {
  const record = leases().get(root)?.record;
  if (record) replaceFile(lockDir(root), `${kind}.json`, `${JSON.stringify({ run: record.run, ...result })}\n`);
}

function release(root: string, lease: Lease): void {
  const path = join(lockDir(root), LOCK_FILE);
  try {
    if (readFileSync(path, "utf8") === lease.text) unlinkSync(path);
  } catch {
    // already gone
  }
}

/** Take the lock, or wait for the run that has it and return its result. */
async function enter(root: string, kind: LockKind): Promise<Result | null> {
  const seen: Seen = { text: "", at: 0 };
  let waitedFor: string | null = null;
  for (;;) {
    const ours = leases().get(root);
    // One that is restarting takes no new runs: `tryTake` finds its record.
    if (ours && ours.record?.restartingAt === undefined) {
      ours.depth++;
      // A new run of this kind under the same lock: the last one's result is old.
      if (ours.record) removeFile(join(lockDir(root), `${kind}.json`));
      return null;
    }
    const got = tryTake(root, seen);
    if ("record" in got) {
      const lease: Lease = { depth: 1, record: got.record, text: got.record ? textOf(got.record) : "" };
      const result = waitedFor === null ? null : readResult(root, kind, waitedFor);
      if (result) {
        if (got.record) release(root, lease);
        return result;
      }
      leases().set(root, lease);
      return null;
    }
    if (got.run !== null) {
      waitedFor = got.run;
      const result = readResult(root, kind, got.run);
      if (result) return result;
    }
    await new Promise((resolve) => setTimeout(resolve, POLL_MS));
  }
}

function leave(root: string): void {
  const lease = leases().get(root);
  if (!lease || --lease.depth > 0) return;
  leases().delete(root);
  if (lease.record && lease.record.restartingAt === undefined) release(root, lease);
}

/** Run `run` holding `root`'s updater lock, or join the other process's run (its throw included). */
export async function withUpdaterLock<T>(root: string, kind: LockKind, run: () => Promise<T>): Promise<T> {
  const joined = await enter(root, kind);
  if (joined) {
    if ("error" in joined) throw new Error(joined.error);
    return joined.value as T;
  }
  try {
    const value = await run();
    publish(root, kind, { value });
    return value;
  } catch (err) {
    publish(root, kind, { error: err instanceof Error ? err.message : String(err) });
    throw err;
  } finally {
    leave(root);
  }
}

/**
 * The restarter is about to start: from here the lock outlives this process.
 * `false` takes that back (nothing was started). No lock held: a no-op.
 */
export function keepLockForRestart(root: string, restarting: boolean): void {
  const lease = leases().get(root);
  if (!lease?.record) return;
  const { pid, startedAt, host, run } = lease.record;
  lease.record = { pid, startedAt, host, run, ...(restarting ? { restartingAt: Date.now() } : {}) };
  const text = textOf(lease.record);
  if (replaceFile(lockDir(root), LOCK_FILE, text)) lease.text = text;
}
