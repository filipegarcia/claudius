import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { tmpdir } from "node:os";
import type { Job, Run } from "@/lib/server/scheduler-store";
import {
  resultRunNote,
  runNoteText,
  RUN_AUTO_MODE_UNCHECKED,
  RUN_ENDED_ON_ERROR,
} from "@/lib/shared/schedule-skip";

/**
 * CC 2.1.337 — "Changed `claude -p` and SDK runs to end with `is_error: true`
 * and exit 1 when auto mode could not check an action".
 *
 * Claudius's scheduled jobs are SDK runs in auto mode with no one to ask
 * (`lib/server/scheduler.ts`). Before, the scheduler read only the result's
 * `subtype`, so a `success` + `is_error: true` result was recorded as
 * Completed, and the SDK's follow-up throw replaced the reason with an exit
 * message. Shapes follow `SDKResultMessage` / `SDKPermissionDenial` in SDK
 * 0.3.337's `sdk.d.ts`.
 */

const query = vi.fn();
vi.mock("@anthropic-ai/claude-agent-sdk", () => ({ query: (...a: unknown[]) => query(...a) }));
const recordSchedulerEvent = vi.fn();
vi.mock("@/lib/server/notification-bus", () => ({
  notificationBus: { recordSchedulerEvent: (...a: unknown[]) => recordSchedulerEvent(...a) },
}));

const jobs = new Map<string, Job>();
const runs = new Map<string, Run[]>();
const appendRun = vi.fn(async (r: Run) => {
  runs.set(r.jobId, [...(runs.get(r.jobId) ?? []), r]);
});
const updateRun = vi.fn(async (r: Run) => {
  runs.set(
    r.jobId,
    (runs.get(r.jobId) ?? []).map((x) => (x.id === r.id ? r : x)),
  );
});
vi.mock("@/lib/server/scheduler-store", () => ({
  appendRun: (r: Run) => appendRun(r),
  updateRun: (r: Run) => updateRun(r),
  listRuns: vi.fn(async (id: string) => [...(runs.get(id) ?? [])].reverse()),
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

function job(over: Partial<Job> = {}): Job {
  return {
    id: "j1",
    name: "nightly",
    cron: "0 3 * * *",
    prompt: "report",
    cwd: tmpdir(),
    enabled: false, // never armed by these tests
    createdAt: 1,
    updatedAt: 1,
    ...over,
  };
}

async function freshScheduler() {
  globalThis.__claudiusScheduler = undefined;
  vi.resetModules();
  return (await import("@/lib/server/scheduler")).scheduler;
}

function stream(...msgs: unknown[]) {
  return (async function* () {
    for (const m of msgs) yield m;
  })();
}

beforeEach(() => {
  jobs.clear();
  runs.clear();
  query.mockReset();
  appendRun.mockClear();
  updateRun.mockClear();
  recordSchedulerEvent.mockClear();
});
afterEach(() => {
  globalThis.__claudiusScheduler = undefined;
});

const UNCHECKED_RESULT = {
  type: "result",
  subtype: "success",
  is_error: true,
  result: "I couldn't run the deploy script.",
  total_cost_usd: 0.02,
  permission_denials: [
    { tool_name: "Bash", tool_use_id: "toolu_1", tool_input: { command: "./deploy.sh" }, auto_mode_unchecked: "no_verdict" },
  ],
};

describe("resultRunNote", () => {
  test("a plain success is not a failure", () => {
    expect(resultRunNote({ subtype: "success", is_error: false, result: "done" })).toBeUndefined();
    expect(resultRunNote({ subtype: "success" })).toBeUndefined();
  });

  test("an error subtype is the reason, as before", () => {
    expect(resultRunNote({ subtype: "error_max_turns", is_error: true })).toBe("error_max_turns");
  });

  test("an action auto mode couldn't check is named, with readable text", () => {
    expect(resultRunNote(UNCHECKED_RESULT)).toBe(RUN_AUTO_MODE_UNCHECKED);
    expect(runNoteText(RUN_AUTO_MODE_UNCHECKED)).toBe("Auto mode couldn't check an action, so it was refused");
  });

  test("SDK 0.3.346 'nobody_to_ask' (needed a person's approval outside auto mode) is named too", () => {
    const r = {
      ...UNCHECKED_RESULT,
      permission_denials: [{ ...UNCHECKED_RESULT.permission_denials[0], auto_mode_unchecked: "nobody_to_ask" }],
    };
    expect(resultRunNote(r)).toBe(RUN_AUTO_MODE_UNCHECKED);
  });

  test("an ordinary denial with is_error falls back to the result's error text, capped", () => {
    const denied = { tool_name: "Bash", tool_use_id: "t", tool_input: {} };
    expect(resultRunNote({ subtype: "success", is_error: true, result: " API Error: 529 ", permission_denials: [denied] })).toBe(
      "API Error: 529",
    );
    const long = resultRunNote({ subtype: "success", is_error: true, result: "x".repeat(1000) })!;
    expect(long.length).toBe(300);
    expect(long.endsWith("…")).toBe(true);
    expect(resultRunNote({ subtype: "success", is_error: true })).toBe(RUN_ENDED_ON_ERROR);
  });
});

describe("fire — an is_error result fails the run", () => {
  test("auto mode's unchecked action is recorded as an error, not Completed", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(stream(UNCHECKED_RESULT));
    await s.runNow("j1");
    const finished = runs.get("j1")!.at(-1)!;
    expect(finished.status).toBe("error");
    expect(finished.note).toBe(RUN_AUTO_MODE_UNCHECKED);
    expect(finished.costUsd).toBe(0.02);
    expect(jobs.get("j1")!.lastStatus).toBe("error");
  });

  test("the SDK's throw after the result keeps the result's reason", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(
      (async function* () {
        yield UNCHECKED_RESULT;
        throw new Error("Claude Code process exited with code 1");
      })(),
    );
    await s.runNow("j1");
    const finished = runs.get("j1")!.at(-1)!;
    expect(finished.status).toBe("error");
    expect(finished.note).toBe(RUN_AUTO_MODE_UNCHECKED);
  });

  test("a throw with no result before it still records the exit message", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(
      (async function* () {
        yield { type: "system", subtype: "init" };
        throw new Error("Claude Code process exited with code 1");
      })(),
    );
    await s.runNow("j1");
    const finished = runs.get("j1")!.at(-1)!;
    expect(finished.status).toBe("error");
    expect(finished.note).toBe("Claude Code process exited with code 1");
  });
});
