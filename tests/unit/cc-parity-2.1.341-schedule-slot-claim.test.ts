import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import { existsSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Job, Run } from "@/lib/server/scheduler-store";

/**
 * CC 2.1.341 parity — "Fixed scheduled tasks sometimes running in several
 * sessions at once". Every Claudius server process (desktop app, dev
 * server, a customization preview's `next dev`) arms every job over the
 * shared ~/.claude/claudius/schedule, so each fired every slot. A timer
 * fire now claims its slot with an exclusive create first.
 */

describe("claimSlot (real store)", () => {
  let home: string;
  let store: typeof import("@/lib/server/scheduler-store");
  const prevHome = process.env.HOME;

  beforeAll(async () => {
    home = mkdtempSync(join(tmpdir(), "claudius-claim-"));
    process.env.HOME = home;
    vi.resetModules();
    vi.doUnmock("@/lib/server/scheduler-store");
    store = await vi.importActual<typeof import("@/lib/server/scheduler-store")>("@/lib/server/scheduler-store");
  });
  afterAll(() => {
    process.env.HOME = prevHome;
    rmSync(home, { recursive: true, force: true });
  });

  test("exactly one of several concurrent claims for a slot wins", async () => {
    const slot = Date.UTC(2026, 11, 11, 3, 0, 0);
    const results = await Promise.all(Array.from({ length: 6 }, () => store.claimSlot("job-a", slot)));
    expect(results.filter(Boolean)).toHaveLength(1);
    // A later slot, or another job, is a separate claim.
    expect(await store.claimSlot("job-a", slot + 60_000)).toBe(true);
    expect(await store.claimSlot("job-b", slot)).toBe(true);
  });

  test("claims older than a day are swept", async () => {
    const old = Date.UTC(2026, 0, 1, 3, 0, 0);
    expect(await store.claimSlot("job-c", old)).toBe(true);
    const later = old + 26 * 60 * 60 * 1000;
    expect(await store.claimSlot("job-c", later)).toBe(true);
    const dir = join(home, ".claude", "claudius", "schedule", "jobs", "job-c");
    await vi.waitFor(() => expect(existsSync(join(dir, `claim-${old}`))).toBe(false));
    expect(readdirSync(dir)).toContain(`claim-${later}`);
  });
});

describe("Scheduler.fire with a slot", () => {
  const query = vi.fn();
  const claimSlot = vi.fn<(id: string, slot: number) => Promise<boolean>>(async () => true);
  const jobs = new Map<string, Job>();
  const runs: Run[] = [];

  beforeEach(() => {
    vi.resetModules();
    vi.doMock("@anthropic-ai/claude-agent-sdk", () => ({ query: (...a: unknown[]) => query(...a) }));
    vi.doMock("@/lib/server/notification-bus", () => ({ notificationBus: { recordSchedulerEvent: vi.fn() } }));
    vi.doMock("@/lib/server/scheduler-store", () => ({
      claimSlot: (id: string, slot: number) => claimSlot(id, slot),
      appendRun: vi.fn(async (r: Run) => void runs.push(r)),
      updateRun: vi.fn(async () => {}),
      listRuns: vi.fn(async () => []),
      saveJob: vi.fn(),
      listJobs: vi.fn(async () => [...jobs.values()]),
      getJob: vi.fn(async (id: string) => jobs.get(id) ?? null),
      patchJob: vi.fn(async (id: string, patch: Partial<Job>) => {
        const cur = jobs.get(id);
        if (!cur) return null;
        const next = { ...cur, ...patch };
        jobs.set(id, next);
        return next;
      }),
    }));
    query.mockReset();
    claimSlot.mockReset();
    jobs.clear();
    runs.length = 0;
    globalThis.__claudiusScheduler = undefined;
  });
  afterEach(() => {
    const s = globalThis.__claudiusScheduler as unknown as { disarm?: (id: string) => void } | undefined;
    s?.disarm?.("j1");
    globalThis.__claudiusScheduler = undefined;
    vi.doUnmock("@anthropic-ai/claude-agent-sdk");
    vi.doUnmock("@/lib/server/notification-bus");
    vi.doUnmock("@/lib/server/scheduler-store");
  });

  function job(over: Partial<Job> = {}): Job {
    return {
      id: "j1",
      name: "every 11",
      cron: "*/11 * * * *",
      prompt: "p",
      cwd: tmpdir(),
      enabled: true,
      createdAt: 1,
      updatedAt: 1,
      ...over,
    };
  }

  test("a process that loses the claim runs nothing and re-arms for the next slot", async () => {
    const { scheduler } = await import("@/lib/server/scheduler");
    const now = Date.now();
    // The slot that just came due, per the job's cron.
    const slot = now - (now % 60_000);
    jobs.set("j1", job({ lastRunAt: undefined }));
    claimSlot.mockResolvedValue(false);
    const fire = (scheduler as unknown as { fire: (j: Job, reArm: boolean, slot?: number) => Promise<unknown> }).fire.bind(
      scheduler,
    );
    await fire(jobs.get("j1")!, true, slot);
    expect(claimSlot).toHaveBeenCalledWith("j1", slot);
    expect(query).not.toHaveBeenCalled();
    expect(runs).toHaveLength(0);
    // Re-armed past the claimed slot, without recording a skip.
    const stored = jobs.get("j1")!;
    expect(stored.nextRunAt).toBeGreaterThan(slot);
    expect(stored.lastSkipReason).toBeUndefined();
  });

  test("Run now never claims a slot", async () => {
    const { scheduler } = await import("@/lib/server/scheduler");
    jobs.set("j1", job({ enabled: false }));
    query.mockReturnValue(
      (async function* () {
        yield { type: "result", subtype: "success", total_cost_usd: 0 };
      })(),
    );
    await scheduler.runNow("j1");
    expect(claimSlot).not.toHaveBeenCalled();
    expect(runs.length).toBeGreaterThan(0);
  });

  test("CLAUDIUS_SCHEDULER_DISABLED=1 arms nothing", async () => {
    const { scheduler } = await import("@/lib/server/scheduler");
    jobs.set("j1", job());
    process.env.CLAUDIUS_SCHEDULER_DISABLED = "1";
    try {
      await scheduler.arm(jobs.get("j1")!);
    } finally {
      delete process.env.CLAUDIUS_SCHEDULER_DISABLED;
    }
    expect(jobs.get("j1")!.nextRunAt).toBeUndefined();
  });
});
