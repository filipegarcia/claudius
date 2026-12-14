import { sanitizeJsonParseReason } from "@/lib/shared/settings-load-error";
import { promises as fs } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import type { ServerEvent } from "@/lib/shared/events";
import type { ScheduleEffort } from "@/lib/shared/schedule-form";

export type Job = {
  id: string;
  name: string;
  cron: string;
  prompt: string;
  /** When set, overrides the system prompt's default model. */
  model?: string;
  /**
   * CC 2.1.312 — the effort level the run uses (SDK `effort` option). Unset
   * means the model's default.
   */
  effort?: ScheduleEffort;
  /** Working directory the one-shot session runs in. */
  cwd: string;
  enabled: boolean;
  createdAt: number;
  updatedAt: number;
  lastRunAt?: number;
  nextRunAt?: number;
  lastStatus?: RunStatus;
  /**
   * CC 2.1.302 parity — "a banner on a routine's page that says why its last
   * run didn't start". Set when a fire is skipped (a `SkipReason` code), cleared
   * when the next run actually starts. `lastSkipAt` lets the UI ignore a skip
   * older than the latest run.
   */
  lastSkipReason?: string;
  lastSkipAt?: number;
};

/**
 * CC 2.1.347 — "Fixed scheduled tasks showing a run as completed when it had
 * ended with a question from Claude": `needs_input` is a finished run that
 * stopped on a question nobody could answer (see `runEndedWithQuestion`).
 */
export type RunStatus = "running" | "success" | "error" | "cancelled" | "skipped" | "needs_input";

export type Run = {
  id: string;
  jobId: string;
  startedAt: number;
  endedAt?: number;
  status: RunStatus;
  /** Reason when status === "skipped" / "cancelled", or why a run failed. */
  note?: string;
  /** pid of the Claudius process that started the run (CC 2.1.302 recovery). */
  pid?: number;
  costUsd?: number;
  inputTokens?: number;
  outputTokens?: number;
  /** Captured ServerEvents from the SSE stream of the one-shot session. */
  transcript?: ServerEvent[];
};

const SCHED_ROOT = join(homedir(), ".claude", "claudius", "schedule");
const JOBS_FILE = join(SCHED_ROOT, "jobs.json");
const MAX_RUNS_PER_JOB = 200;

async function ensureRoot(): Promise<void> {
  await fs.mkdir(SCHED_ROOT, { recursive: true });
}

/**
 * CC 2.1.328 — "Fixed saving a scheduled task erasing the project's other
 * saved tasks when the scheduled tasks file can't be read". A `jobs.json` that
 * parses but has no `jobs` array (a hand edit, a partial restore) used to read
 * as empty, and the next new job wrote `{ jobs: [thatOne] }` over it. Now it
 * throws, so every write path (which all read first) refuses instead.
 */
export class JobsFileShapeError extends Error {
  readonly path: string;
  constructor(path: string, reason = `it doesn't list its jobs under a "jobs" array`) {
    super(`Couldn't read ${path}: ${reason}. Nothing was saved; fix or move the file.`);
    this.name = "JobsFileShapeError";
    this.path = path;
  }
}

export async function listJobs(): Promise<Job[]> {
  let buf: string;
  try {
    buf = await fs.readFile(JOBS_FILE, "utf8");
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return [];
    throw err;
  }
  // A parse error throws too: never fall back to [] over a file we couldn't
  // read, or the next write replaces it.
  let parsed: { jobs?: unknown } | null;
  try {
    parsed = JSON.parse(buf) as { jobs?: unknown } | null;
  } catch (err) {
    throw new JobsFileShapeError(
      JOBS_FILE,
      `it isn't valid JSON (${sanitizeJsonParseReason(err instanceof Error ? err.message : String(err))})`,
    );
  }
  if (!parsed || typeof parsed !== "object" || !Array.isArray(parsed.jobs)) {
    throw new JobsFileShapeError(JOBS_FILE);
  }
  return parsed.jobs as Job[];
}

/**
 * Write via temp file + rename so a concurrent `listJobs()` reads either the
 * old or the new file, never a half-written one (a torn read throws on
 * `JSON.parse` and the caller sees every job vanish).
 */
async function writeJobs(jobs: Job[]): Promise<void> {
  await ensureRoot();
  const tmp = `${JOBS_FILE}.${process.pid}.${Date.now()}.tmp`;
  await fs.writeFile(tmp, JSON.stringify({ jobs }, null, 2) + "\n", "utf8");
  await fs.rename(tmp, JOBS_FILE);
}

declare global {
  var __claudiusJobsLock: Promise<unknown> | undefined;
}

/**
 * Serialize every read-modify-write of `jobs.json`. Without it, two writes
 * milliseconds apart (a run finishing while the user creates or deletes a
 * job) each read the same file and the later write silently drops the
 * earlier one — CC 2.1.292's "saved tasks ignoring later creates and
 * deletes" in Claudius's own scheduler. Kept on `globalThis` so every route
 * bundle shares one queue (same reason the Scheduler instance is).
 */
function withJobsLock<T>(fn: () => Promise<T>): Promise<T> {
  const run = (globalThis.__claudiusJobsLock ?? Promise.resolve()).then(fn, fn);
  globalThis.__claudiusJobsLock = run.catch(() => {});
  return run;
}

export async function getJob(id: string): Promise<Job | null> {
  const all = await listJobs();
  return all.find((j) => j.id === id) ?? null;
}

/** Insert or replace a whole job (create path). */
export async function saveJob(job: Job): Promise<void> {
  await withJobsLock(async () => {
    const all = await listJobs();
    const idx = all.findIndex((j) => j.id === job.id);
    if (idx === -1) all.push(job);
    else all[idx] = job;
    await writeJobs(all);
  });
}

/**
 * Merge `patch` into the job as it is stored NOW and return the result.
 * Returns null — writing nothing — when the job no longer exists: a run that
 * finishes after its job was deleted must not bring it back, and a field the
 * user changed mid-run must not be reverted by a stale snapshot.
 */
export async function patchJob(id: string, patch: Partial<Omit<Job, "id">>): Promise<Job | null> {
  return withJobsLock(async () => {
    const all = await listJobs();
    const idx = all.findIndex((j) => j.id === id);
    if (idx === -1) return null;
    const next: Job = { ...all[idx], ...patch, id };
    all[idx] = next;
    await writeJobs(all);
    return next;
  });
}

export async function deleteJob(id: string): Promise<boolean> {
  const removed = await withJobsLock(async () => {
    const all = await listJobs();
    const next = all.filter((j) => j.id !== id);
    if (next.length === all.length) return false;
    await writeJobs(next);
    return true;
  });
  if (!removed) return false;
  // Best-effort: clear runs file too.
  try {
    await fs.rm(runsFile(id));
  } catch {
    // ignore
  }
  try {
    await fs.rm(archiveFile(id));
  } catch {
    // ignore
  }
  try {
    await fs.rmdir(jobDir(id));
  } catch {
    // ignore
  }
  return true;
}

function jobDir(jobId: string): string {
  return join(SCHED_ROOT, "jobs", jobId);
}

function runsFile(jobId: string): string {
  return join(jobDir(jobId), "runs.jsonl");
}

function archiveFile(jobId: string): string {
  return join(jobDir(jobId), "runs.archive.jsonl");
}

/** Claim files older than this are swept (a daily job's slot + slack). */
const CLAIM_MAX_AGE_MS = 25 * 60 * 60 * 1000;

/**
 * CC 2.1.341 parity — "Fixed scheduled tasks sometimes running in several
 * sessions at once". Every Claudius server process (the desktop app, a dev
 * server, a customization preview's `next dev`) boots its own Scheduler over
 * this shared directory and arms every enabled job. The in-memory `inFlight`
 * guard only works within one process, so each process fired every slot.
 *
 * Claim a timer slot before running it: an exclusive create (`wx`) of
 * `claim-<slotMs>` in the job's folder. Exactly one process wins a slot;
 * the others see EEXIST and stand down. Any other error claims anyway, so
 * a read-only or odd filesystem never stops a job from running. Old claim
 * files are swept as a side effect.
 */
export async function claimSlot(jobId: string, slotMs: number): Promise<boolean> {
  const dir = jobDir(jobId);
  const file = join(dir, `claim-${Math.trunc(slotMs)}`);
  try {
    await fs.mkdir(dir, { recursive: true });
    await fs.writeFile(file, String(process.pid), { encoding: "utf8", flag: "wx" });
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === "EEXIST") return false;
    return true;
  }
  void sweepClaims(dir, slotMs);
  return true;
}

async function sweepClaims(dir: string, nowSlotMs: number): Promise<void> {
  try {
    for (const name of await fs.readdir(dir)) {
      const m = /^claim-(\d+)$/.exec(name);
      if (m && nowSlotMs - Number(m[1]) > CLAIM_MAX_AGE_MS) {
        await fs.rm(join(dir, name), { force: true });
      }
    }
  } catch {
    // best effort
  }
}

export async function appendRun(run: Run): Promise<void> {
  const file = runsFile(run.jobId);
  await fs.mkdir(dirname(file), { recursive: true });
  await fs.appendFile(file, JSON.stringify(run) + "\n", "utf8");
  await rotateIfNeeded(run.jobId);
}

export async function updateRun(run: Run): Promise<void> {
  const file = runsFile(run.jobId);
  let lines: string[] = [];
  try {
    const buf = await fs.readFile(file, "utf8");
    lines = buf.split("\n").filter(Boolean);
  } catch {
    return;
  }
  const next = lines.map((l) => {
    try {
      const r = JSON.parse(l) as Run;
      if (r.id === run.id) return JSON.stringify(run);
      return l;
    } catch {
      return l;
    }
  });
  await fs.writeFile(file, next.join("\n") + "\n", "utf8");
}

export async function listRuns(jobId: string, limit = 50): Promise<Run[]> {
  const file = runsFile(jobId);
  try {
    const buf = await fs.readFile(file, "utf8");
    const out: Run[] = [];
    for (const line of buf.split("\n")) {
      if (!line.trim()) continue;
      try {
        out.push(JSON.parse(line) as Run);
      } catch {
        // skip
      }
    }
    return out.slice(-limit).reverse();
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return [];
    throw err;
  }
}

async function rotateIfNeeded(jobId: string): Promise<void> {
  const file = runsFile(jobId);
  let buf: string;
  try {
    buf = await fs.readFile(file, "utf8");
  } catch {
    return;
  }
  const lines = buf.split("\n").filter(Boolean);
  if (lines.length <= MAX_RUNS_PER_JOB) return;
  const overflow = lines.length - MAX_RUNS_PER_JOB;
  const archive = lines.slice(0, overflow);
  const keep = lines.slice(overflow);
  await fs.appendFile(archiveFile(jobId), archive.join("\n") + "\n", "utf8");
  await fs.writeFile(file, keep.join("\n") + "\n", "utf8");
}
