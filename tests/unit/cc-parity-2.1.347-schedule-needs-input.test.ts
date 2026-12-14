import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { tmpdir } from "node:os";
import type { Job, Run } from "@/lib/server/scheduler-store";
import {
  NO_TOOL_CALLS,
  questionRunNote,
  runNoteText,
  RUN_AUTO_MODE_UNCHECKED,
  RUN_ENDED_WITH_QUESTION,
  trackLastToolCalls,
  type LastToolCalls,
} from "@/lib/shared/schedule-skip";

/**
 * CC 2.1.347 — "[Claude Code on the web] Fixed scheduled tasks showing a run
 * as completed when it had ended with a question from Claude".
 *
 * Claudius's scheduled jobs run with `permissionPrompts: "none"`, so an
 * AskUserQuestion is denied at once and listed in the result's
 * `permission_denials`. The result is still `success`, so the run used to be
 * recorded as Completed. Now it is `needs_input`, with a past-tense note that
 * carries the question, but only when the denied question is among the run's
 * last top-level tool calls (nothing ran after it). Shapes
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

const Q = "Which branch should I report on?";
const NOTE = `Claude stopped on a question nobody was there to answer: ${Q}`;

const QUESTION_DENIAL = {
  tool_name: "AskUserQuestion",
  tool_use_id: "toolu_q",
  tool_input: { questions: [{ question: Q, options: [{ label: "main" }, { label: "release/*" }] }] },
};

function assistant(content: unknown[], parent: string | null = null, id?: string) {
  return { type: "assistant", parent_tool_use_id: parent, message: { id, role: "assistant", content } };
}

const ASK_BLOCK = { type: "tool_use", id: "toolu_q", name: "AskUserQuestion", input: QUESTION_DENIAL.tool_input };
const BASH_BLOCK = { type: "tool_use", id: "toolu_bash", name: "Bash", input: { command: "git log" } };
const DENIED = {
  type: "user",
  parent_tool_use_id: null,
  message: {
    role: "user",
    content: [{ type: "tool_result", tool_use_id: "toolu_q", is_error: true, content: "No one is here to answer." }],
  },
};
const TEXT_QUESTION = assistant([{ type: "text", text: Q }]);

function result(over: Record<string, unknown> = {}) {
  return { type: "result", subtype: "success", is_error: false, result: "Which branch?", total_cost_usd: 0.01, ...over };
}

function track(...msgs: ReturnType<typeof assistant>[]): LastToolCalls {
  return msgs.reduce(trackLastToolCalls, NO_TOOL_CALLS);
}

describe("trackLastToolCalls", () => {
  test("keeps the latest top-level message's tool calls; text-only and subagent frames don't reset it", () => {
    const last = track(assistant([ASK_BLOCK]), assistant([BASH_BLOCK], "toolu_task"), TEXT_QUESTION);
    expect([...last.ids]).toEqual(["toolu_q"]);
  });

  test("a later tool call replaces the earlier ones", () => {
    expect([...track(assistant([ASK_BLOCK]), TEXT_QUESTION, assistant([BASH_BLOCK])).ids]).toEqual(["toolu_bash"]);
  });

  test("per-block frames of one message (same message.id) are grouped", () => {
    const last = track(assistant([ASK_BLOCK], null, "msg_1"), assistant([BASH_BLOCK], null, "msg_1"));
    expect([...last.ids].sort()).toEqual(["toolu_bash", "toolu_q"]);
    // A different message id starts over.
    expect([...trackLastToolCalls(last, assistant([BASH_BLOCK], null, "msg_2")).ids]).toEqual(["toolu_bash"]);
  });
});

describe("questionRunNote", () => {
  const endedOnAsk = track(assistant([ASK_BLOCK]), TEXT_QUESTION);

  test("a denied AskUserQuestion that was the last tool call ends the run on that question", () => {
    expect(questionRunNote(result({ permission_denials: [QUESTION_DENIAL] }), endedOnAsk)).toBe(NOTE);
  });

  test("a question Claude moved past (more tool calls after it) is not how the run ended", () => {
    const movedOn = track(assistant([ASK_BLOCK]), assistant([BASH_BLOCK]), assistant([{ type: "text", text: "Done." }]));
    expect(questionRunNote(result({ permission_denials: [QUESTION_DENIAL] }), movedOn)).toBeUndefined();
  });

  test("a subagent's denied question is not the run's last word", () => {
    const fromSubagent = track(assistant([ASK_BLOCK], "toolu_task"), TEXT_QUESTION);
    expect(questionRunNote(result({ permission_denials: [QUESTION_DENIAL] }), fromSubagent)).toBeUndefined();
  });

  test("plain-text questions and other denials are not guessed at", () => {
    expect(questionRunNote(result(), endedOnAsk)).toBeUndefined();
    expect(questionRunNote(result(), track(TEXT_QUESTION))).toBeUndefined();
    const bashDenied = { tool_name: "Bash", tool_use_id: "toolu_bash", tool_input: {} };
    expect(questionRunNote(result({ permission_denials: [bashDenied] }), track(assistant([BASH_BLOCK])))).toBeUndefined();
  });

  test("an error subtype (the turn broke off) stays a failure", () => {
    const r = result({ subtype: "error_max_turns", is_error: true, permission_denials: [QUESTION_DENIAL] });
    expect(questionRunNote(r, endedOnAsk)).toBeUndefined();
  });

  test("falls back to the result text, then to the bare reason, and clips long questions", () => {
    const noInput = { ...QUESTION_DENIAL, tool_input: {} };
    expect(questionRunNote(result({ permission_denials: [noInput] }), endedOnAsk)).toBe(
      "Claude stopped on a question nobody was there to answer: Which branch?",
    );
    expect(questionRunNote(result({ result: "  ", permission_denials: [noInput] }), endedOnAsk)).toBe(
      RUN_ENDED_WITH_QUESTION,
    );
    const long = { ...QUESTION_DENIAL, tool_input: { questions: [{ question: "x".repeat(400) }] } };
    const note = questionRunNote(result({ permission_denials: [long] }), endedOnAsk)!;
    expect(note).toBe(`Claude stopped on a question nobody was there to answer: ${"x".repeat(299)}…`);
  });

  test("the bare reason reads in past tense and promises no way to answer", () => {
    expect(runNoteText(RUN_ENDED_WITH_QUESTION)).toBe("Claude stopped on a question nobody was there to answer");
  });
});

describe("fire — a run that ended on a question", () => {
  test("is recorded as needs_input, not success, with the question in the note and notification", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(
      stream(assistant([ASK_BLOCK]), DENIED, TEXT_QUESTION, result({ permission_denials: [QUESTION_DENIAL] })),
    );
    await s.runNow("j1");
    const finished = runs.get("j1")!.at(-1)!;
    expect(finished.status).toBe("needs_input");
    expect(finished.note).toBe(NOTE);
    expect(finished.costUsd).toBe(0.01);
    expect(jobs.get("j1")!.lastStatus).toBe("needs_input");
    expect(recordSchedulerEvent).toHaveBeenCalledWith(
      expect.any(String),
      finished.id,
      "j1",
      expect.objectContaining({ type: "run_finished", status: "needs_input", note: NOTE }),
    );
  });

  test("an is_error result from the denied question, then the SDK's exit throw, still reads needs_input", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(
      (async function* () {
        yield assistant([ASK_BLOCK]);
        yield DENIED;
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
    expect(finished.note).toBe(NOTE);
    expect(jobs.get("j1")!.lastStatus).toBe("needs_input");
  });

  test("a question followed by more work completes", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(
      stream(
        assistant([ASK_BLOCK]),
        DENIED,
        assistant([{ type: "text", text: "I'll report on main." }, BASH_BLOCK]),
        assistant([{ type: "text", text: "Report written." }]),
        result({ result: "Report written.", permission_denials: [QUESTION_DENIAL] }),
      ),
    );
    await s.runNow("j1");
    const finished = runs.get("j1")!.at(-1)!;
    expect(finished.status).toBe("success");
    expect(finished.note).toBeUndefined();
  });

  test("a question followed by an action auto mode couldn't check still fails as 2.1.337", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(
      stream(
        assistant([ASK_BLOCK]),
        DENIED,
        assistant([BASH_BLOCK]),
        result({
          is_error: true,
          result: "Stopped.",
          permission_denials: [
            QUESTION_DENIAL,
            { tool_name: "Bash", tool_use_id: "toolu_bash", tool_input: {}, auto_mode_unchecked: "no_verdict" },
          ],
        }),
      ),
    );
    await s.runNow("j1");
    const finished = runs.get("j1")!.at(-1)!;
    expect(finished.status).toBe("error");
    expect(finished.note).toBe(RUN_AUTO_MODE_UNCHECKED);
  });

  test("a plain success still completes", async () => {
    const s = await freshScheduler();
    jobs.set("j1", job());
    query.mockReturnValue(stream(assistant([{ type: "text", text: "All green." }]), result({ result: "All green." })));
    await s.runNow("j1");
    expect(runs.get("j1")!.at(-1)!.status).toBe("success");
  });
});
