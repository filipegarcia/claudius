import { execFileSync } from "node:child_process";
import {
  linkSync,
  mkdirSync,
  readFileSync,
  rmdirSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { homedir, hostname } from "node:os";
import { join } from "node:path";

/**
 * U14c1 — one scheduler per jobs.json. Every Claudius process that runs
 * scheduled jobs (the desktop app's Next, the Rust server, the native app)
 * shares ~/.claude/claudius/schedule; two of them arming the same jobs would
 * each fire every slot. So `scheduler.boot()` first takes `scheduler.lock`
 * next to jobs.json: the process that holds it runs the jobs, the others
 * leave them alone and try again every 30 s.
 *
 * The lock holds its holder as JSON, `{pid, startedAt, host}`, written whole
 * to a temp file and hard-linked into place (only one link can win). A lock
 * whose holder is alive (its pid exists and started when the lock says,
 * within START_SLACK_MS, so a reused pid isn't mistaken for it) is someone
 * else's; one held by a dead process, or unreadable, is taken over (the
 * takeover holds the `scheduler.lock.takeover` directory while it removes
 * exactly what it judged stale). The holder releases it on exit. A file
 * system the lock can't be written on runs the scheduler unlocked, as
 * before. The Rust port (`claudius_core::scheduler_lock`) reads and writes
 * the same file.
 */

export const LOCK_FILE = "scheduler.lock";
export const TAKEOVER_DIR = "scheduler.lock.takeover";
/** A takeover directory older than this was left by a process that died in it. */
export const TAKEOVER_STALE_MS = 10_000;
/** How far a live pid's start may be from the lock's `startedAt` and still be its holder. */
export const START_SLACK_MS = 2_000;
/** How often a scheduler that isn't the owner asks again. */
export const LOCK_RETRY_MS = 30_000;

export type LockHolder = { pid: number; startedAt: number; host: string };
/** What an `acquire()` found: ours, another live process's, or no lock to be had. */
export type Acquire = "held" | "elsewhere" | "unlocked";
export type LockState = "unknown" | Acquire;

declare global {
  var __claudiusSchedulerLocks: Map<string, SchedulerLock> | undefined;
  var __claudiusProcessStartedAt: number | undefined;
}

/** When this process started (ms since the epoch), fixed for its life (HMR included). */
export function selfStartedAt(): number {
  globalThis.__claudiusProcessStartedAt ??= Math.round(Date.now() - process.uptime() * 1000);
  return globalThis.__claudiusProcessStartedAt;
}

/** True when a process with this pid exists (signal 0 only probes; EPERM is alive). */
function pidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return (err as NodeJS.ErrnoException).code === "EPERM";
  }
}

/**
 * When `pid` started, from `ps -o lstart=` (to the second); `null` where it
 * can't be read (no such process, no `ps`).
 */
export function processStartMs(pid: number): number | null {
  if (pid === process.pid) return selfStartedAt();
  try {
    const out = execFileSync("ps", ["-o", "lstart=", "-p", String(pid)], {
      encoding: "utf8",
      env: { ...process.env, LC_ALL: "C" },
      stdio: ["ignore", "pipe", "ignore"],
      timeout: 2_000,
    });
    const at = Date.parse(out.trim());
    return Number.isFinite(at) ? at : null;
  } catch {
    return null;
  }
}

/** A lock file's holder, or `null` unless it has a numeric `pid` and `startedAt`. */
export function parseHolder(text: string): LockHolder | null {
  try {
    const v = JSON.parse(text) as Partial<LockHolder> | null;
    if (!v || typeof v.pid !== "number" || typeof v.startedAt !== "number") return null;
    return { pid: v.pid, startedAt: v.startedAt, host: typeof v.host === "string" ? v.host : "" };
  } catch {
    return null;
  }
}

/** Whether the holder still runs: its pid is alive and started when the lock says. */
export function holderAlive(h: LockHolder): boolean {
  if (!pidAlive(h.pid)) return false;
  const at = processStartMs(h.pid);
  return at === null || Math.abs(at - h.startedAt) <= START_SLACK_MS;
}

export class SchedulerLock {
  state: LockState = "unknown";
  private exitHook = false;

  constructor(readonly root: string) {}

  get path(): string {
    return join(this.root, LOCK_FILE);
  }

  /** This process as the lock records it. */
  me(): LockHolder {
    return { pid: process.pid, startedAt: selfStartedAt(), host: hostname() };
  }

  readHolder(): LockHolder | null {
    try {
      return parseHolder(readFileSync(this.path, "utf8"));
    } catch {
      return null;
    }
  }

  /** Take the lock unless another live process holds it. */
  acquire(): Acquire {
    this.state = this.tryAcquire();
    if (this.state === "held" && !this.exitHook) {
      this.exitHook = true;
      process.once("exit", () => this.release());
    }
    return this.state;
  }

  private tryAcquire(): Acquire {
    try {
      mkdirSync(this.root, { recursive: true });
    } catch {
      return "unlocked";
    }
    // Three rounds: a stale lock removed in one is raced for in the next.
    for (let round = 0; round < 3; round++) {
      const linked = this.linkOurs();
      if (linked === null) return "unlocked";
      if (linked) return "held";
      let seen: string;
      try {
        seen = readFileSync(this.path, "utf8");
      } catch {
        continue; // gone between the link and the read: race again
      }
      const h = parseHolder(seen);
      // Alive with our pid: this process. Our pid with another start time
      // was a dead holder's: stale, rewritten with ours.
      if (h && holderAlive(h)) return h.pid === process.pid ? "held" : "elsewhere";
      if (!this.takeOver(seen)) return "elsewhere";
    }
    return "elsewhere";
  }

  /** Our record, whole, linked into place: `false` when a lock is there, `null` on another error. */
  private linkOurs(): boolean | null {
    const tmp = join(this.root, `${LOCK_FILE}.${process.pid}.${Date.now()}.tmp`);
    try {
      writeFileSync(tmp, `${JSON.stringify(this.me())}\n`);
    } catch {
      return null;
    }
    try {
      linkSync(tmp, this.path);
      return true;
    } catch (err) {
      return (err as NodeJS.ErrnoException).code === "EEXIST" ? false : null;
    } finally {
      try {
        unlinkSync(tmp);
      } catch {
        // already gone
      }
    }
  }

  /** Remove the stale lock `seen`, holding the takeover directory; `false` while another process does. */
  private takeOver(seen: string): boolean {
    const dir = join(this.root, TAKEOVER_DIR);
    try {
      mkdirSync(dir);
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== "EEXIST") return false;
      try {
        if (Date.now() - statSync(dir).mtimeMs > TAKEOVER_STALE_MS) {
          rmdirSync(dir);
          return true;
        }
      } catch {
        // gone meanwhile: race again
        return true;
      }
      return false;
    }
    try {
      if (readFileSync(this.path, "utf8") === seen) unlinkSync(this.path);
    } catch {
      // gone meanwhile
    }
    try {
      rmdirSync(dir);
    } catch {
      // already gone
    }
    return true;
  }

  /** Give the lock up if this process holds it. */
  release(): void {
    if (this.state === "held" && this.readHolder()?.pid === process.pid) {
      try {
        unlinkSync(this.path);
      } catch {
        // already gone
      }
    }
    this.state = "unknown";
  }
}

/** scheduler-store.ts's SCHED_ROOT, read the same way (at import). */
const DEFAULT_ROOT = join(homedir(), ".claude", "claudius", "schedule");

/** The lock of the store at `root` (default ~/.claude/claudius/schedule), one per process. */
export function schedulerLock(root = DEFAULT_ROOT): SchedulerLock {
  globalThis.__claudiusSchedulerLocks ??= new Map();
  let lock = globalThis.__claudiusSchedulerLocks.get(root);
  if (!lock) {
    lock = new SchedulerLock(root);
    globalThis.__claudiusSchedulerLocks.set(root, lock);
  }
  return lock;
}
