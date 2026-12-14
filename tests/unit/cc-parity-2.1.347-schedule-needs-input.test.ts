import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { tmpdir } from "node:os";
import type { Job, Run } from "@/lib/server/scheduler-store";
import {
  runEndedWithQuestion,
  runNoteText,
  RUN_AUTO_MODE_UNCHECKED,
  RUN_ENDED_WITH_QUESTION,
} from "@/lib/shared/schedule-skip";

/**
 * CC 2.1.347 — "[Claude Code on the web] Fixed scheduled tasks showing a run
 * as completed when it had ended with a question from Claude".
 *
 * Claudius's scheduled jobs run with `permissionPrompts: "none"`, so an
 * AskUserQuestion is denied at once and listed in the result's
 * `permission_denials`. The result is still `success`, so the run used to be
 * recorded as Completed. Now it is `needs_input` with a readable note. Shapes
 * follow `SDKResultMessage` / `SDKPermissionDenial` / `SDKAssistantMessage`
 * in SDK 0.3.347's `sdk.d.ts`.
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

const QUESTION_DENIAL = {
  tool_name: "AskUserQuestion",
  tool_use_id: "toolu_q",
  tool_input: { questions: [{ question: "Which branch should I report on?" }] },
};

function assistant(content: unknown[], parent: string | null = null) {
  return { type: "assistant", parent_tool_use_id: parent, message: { role: "assistant", content } };
}

const ASK_BLOCK = { type: "tool_use", id: "toolu_q", name: "AskUserQuestion", input: {} };
const TEXT_QUESTION = assistant([{ type: "text", text: "Which branch should I report on?" }]);

function result(over: Record<string, unknown> = {}) {
  return { type: "result", subtype: "success", is_error: false, result: "Which branch?", total_cost_usd: 0.01, ...over };
}

describe("runEndedWithQuestion", () => {
  test("a denied AskUserQuestion in permission_denials is a question", () => {
    expect(runEndedWithQuestion(result({ permission_denials: [QUESTION_DENIAL] }), TEXT_QUESTION)).toBe(true);
  });

  test("the last top-level assistant calling AskUserQuestion is a question", () => {
    expect(runEndedWithQuestion(result(), assistant([{ type: "text", text: "One thing first." }, ASK_BLOCK]))).toBe(true);
  });

  test("a subagent's AskUserQuestion is not the run's last word", () => {
    expect(runEndedWithQuestion(result(), assistant([ASK_BLOCK], "toolu_task"))).toBe(false);
  });

  test("plain-text questions and other denials are not guessed at", () => {
    expect(runEndedWithQuestion(result(), TEXT_QUESTION)).toBe(false);
    expect(runEndedWithQuestion(result(), null)).toBe(false);
    expect(
      runEndedWithQuestion(result({ permission_denials: [{ tool_name: "Bash", tool_use_id: "t", tool_input: {} }] }), TEXT_QUESTION),
    ).toBe(false);
  });

  test("an error subtype (the turn broke off) stays a failure", () => {
    expect(runEndedWithQuestion(result({ subtype: "error_max_turns", is_error: true, permission_denials: [QUESTION_DENIAL] }))).toBe(
      false,
    );
  });

  test("the note reads in words", () => {
    expect(runNoteText(RUN_ENDED_WITH_QUESTION)).toBe("Claude asked a question and is waiting for an answer");
  });
});

describe("fire — a run that ended on a question needs input", () => {
  test("is recorded as needs_input, not success, with a readable notification", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(
      stream(assistant([ASK_BLOCK]), TEXT_QUESTION, result({ permission_denials: [QUESTION_DENIAL] })),
    );
    await s.runNow("j1");
    const finished = runs.get("j1")!.at(-1)!;
    expect(finished.status).toBe("needs_input");
    expect(finished.note).toBe(RUN_ENDED_WITH_QUESTION);
    expect(finished.costUsd).toBe(0.01);
    expect(jobs.get("j1")!.lastStatus).toBe("needs_input");
    expect(recordSchedulerEvent).toHaveBeenCalledWith(
      expect.any(String),
      finished.id,
      "j1",
      expect.objectContaining({
        type: "run_finished",
        status: "needs_input",
        note: "Claude asked a question and is waiting for an answer",
      }),
    );
  });

  test("an is_error result from the denied question, then the SDK's exit throw, still needs input", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(
      (async function* () {
        yield TEXT_QUESTION;
        yield result({
          is_error: true,
          permission_denials: [{ ...QUESTION_DENIAL, auto_mode_unchecked: "nobody_to_ask" }],
        });
        throw new Error("Claude Code process exited with code 1");
      })(),
    );
    await s.runNow("j1");
    const finished = runs.get("j1")!.at(-1)!;
    expect(finished.status).toBe("needs_input");
    expect(finished.note).toBe(RUN_ENDED_WITH_QUESTION);
    expect(jobs.get("j1")!.lastStatus).toBe("needs_input");
  });

  test("a plain success still completes, and an unchecked non-question action still fails", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(stream(assistant([{ type: "text", text: "All green." }]), result({ result: "All green." })));
    await s.runNow("j1");
    expect(runs.get("j1")!.at(-1)!.status).toBe("success");

    query.mockReturnValue(
      stream(
        result({
          is_error: true,
          permission_denials: [{ tool_name: "Bash", tool_use_id: "t", tool_input: {}, auto_mode_unchecked: "no_verdict" }],
        }),
      ),
    );
    await s.runNow("j1");
    const failed = runs.get("j1")!.at(-1)!;
    expect(failed.status).toBe("error");
    expect(failed.note).toBe(RUN_AUTO_MODE_UNCHECKED);
  });
});
