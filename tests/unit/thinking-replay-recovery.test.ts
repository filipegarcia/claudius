import { describe, expect, test } from "vitest";
import type { SessionMessage } from "@anthropic-ai/claude-agent-sdk";
import {
  buildReplayedTurnReminder,
  describeToolUse,
  isThinkingReplayErrorText,
  planThinkingReplayRecovery,
  thinkingReplayErrorFrom,
} from "@/lib/server/thinking-replay-recovery";

const REAL_ERROR =
  "API Error: 400 messages.25.content.23: `thinking` or `redacted_thinking` blocks in the latest assistant message cannot be modified. These blocks must remain as they were in the original response.";

function msg(
  type: SessionMessage["type"],
  uuid: string,
  content: unknown,
): SessionMessage {
  return {
    type,
    uuid,
    session_id: "s",
    message: { role: type, content },
    parent_tool_use_id: null,
  } as SessionMessage;
}

describe("isThinkingReplayErrorText", () => {
  test("matches the real thinking-block 400 (any content index)", () => {
    expect(isThinkingReplayErrorText(REAL_ERROR)).toBe(true);
    expect(
      isThinkingReplayErrorText(
        "messages.4.content.1: `thinking` or `redacted_thinking` blocks in the latest assistant message cannot be modified.",
      ),
    ).toBe(true);
  });

  test("does NOT match the transient socket error or unrelated 400s", () => {
    expect(
      isThinkingReplayErrorText(
        "API Error: The socket connection was closed unexpectedly.",
      ),
    ).toBe(false);
    expect(
      isThinkingReplayErrorText("API Error: 400 messages: roles must alternate"),
    ).toBe(false);
    // A thinking-related message that is not the immutability rejection.
    expect(
      isThinkingReplayErrorText("thinking budget exceeded the maximum"),
    ).toBe(false);
  });
});

describe("thinkingReplayErrorFrom", () => {
  test("extracts the error text from a synthetic assistant message", () => {
    const m = {
      type: "assistant",
      message: { role: "assistant", content: [{ type: "text", text: REAL_ERROR }] },
    };
    expect(thinkingReplayErrorFrom(m)).toBe(REAL_ERROR);
  });

  test("ignores non-assistant records and unrelated assistant text", () => {
    expect(
      thinkingReplayErrorFrom({
        type: "user",
        message: { role: "user", content: REAL_ERROR },
      }),
    ).toBeNull();
    expect(
      thinkingReplayErrorFrom({
        type: "assistant",
        message: { role: "assistant", content: [{ type: "text", text: "all done" }] },
      }),
    ).toBeNull();
    expect(thinkingReplayErrorFrom(null)).toBeNull();
  });
});

describe("planThinkingReplayRecovery", () => {
  test("rewinds to the assistant boundary before the last real prompt", () => {
    const messages: SessionMessage[] = [
      msg("user", "u0", "first prompt"),
      msg("assistant", "a0", [{ type: "text", text: "ok" }]),
      // The prompt that kicked off the poisoned turn.
      msg("user", "u1", "all 14, in batches"),
      // Poisoned turn (interleaved thinking + tool_use), then its tool traffic.
      msg("assistant", "a1", [
        { type: "thinking", thinking: "", signature: "sig" },
        { type: "tool_use", id: "t1", name: "Bash", input: {} },
      ]),
      msg("user", "tr1", [{ type: "tool_result", tool_use_id: "t1", content: "out" }]),
    ];

    const plan = planThinkingReplayRecovery(messages);
    expect(plan).toEqual({
      resumeAt: "a0",
      replayPrompt: "all 14, in batches",
      replayPromptUuid: "u1",
      droppedToolUses: ["Bash"],
    });
  });

  test("skips tool_result-only user records when finding the prompt", () => {
    const messages: SessionMessage[] = [
      msg("assistant", "a0", [{ type: "text", text: "ok" }]),
      msg("user", "u1", "real prompt"),
      msg("assistant", "a1", [{ type: "tool_use", id: "t1", name: "Bash", input: {} }]),
      // Trailing tool_result user record must not be mistaken for the prompt.
      msg("user", "tr1", [{ type: "tool_result", tool_use_id: "t1", content: "out" }]),
    ];
    const plan = planThinkingReplayRecovery(messages);
    expect(plan?.resumeAt).toBe("a0");
    expect(plan?.replayPrompt).toBe("real prompt");
  });

  test("rewinds past the poisoned turn even after a fresh prompt was sent (already-wedged session)", () => {
    // The session wedged on a1, then the user sent another prompt (u2) which
    // also 400s because a1 is still replayed. Recovery must rewind past a1 —
    // anchoring on the *last* prompt (u2) would resume at the poison.
    const messages: SessionMessage[] = [
      msg("assistant", "a0", [{ type: "text", text: "ok" }]),
      msg("user", "u1", "all 14, in batches"),
      msg("assistant", "a1", [
        { type: "thinking", thinking: "", signature: "sig" },
        { type: "tool_use", id: "t1", name: "Bash", input: {} },
      ]),
      msg("user", "tr1", [{ type: "tool_result", tool_use_id: "t1", content: "out" }]),
      // Fresh prompt the user typed after it wedged.
      msg("user", "u2", "are you stuck?"),
    ];
    const plan = planThinkingReplayRecovery(messages);
    expect(plan?.resumeAt).toBe("a0");
    expect(plan?.replayPrompt).toBe("all 14, in batches");
    expect(plan?.replayPromptUuid).toBe("u1");
  });

  test("returns null when the poisoned turn was the very first turn", () => {
    // No assistant boundary precedes the only real prompt → nothing safe to
    // resume at.
    const messages: SessionMessage[] = [
      msg("user", "u1", "first and only prompt"),
      msg("assistant", "a1", [{ type: "thinking", thinking: "", signature: "s" }]),
    ];
    expect(planThinkingReplayRecovery(messages)).toBeNull();
  });

  test("returns null when there is no real user prompt", () => {
    const messages: SessionMessage[] = [
      msg("assistant", "a0", [{ type: "text", text: "hi" }]),
      msg("user", "tr1", [{ type: "tool_result", tool_use_id: "t1", content: "out" }]),
    ];
    expect(planThinkingReplayRecovery(messages)).toBeNull();
  });
});

// CC 2.1.349 parity — "a resumed session sometimes running a command or edit
// again … Claude is now told that it may have run already". Claudius's own
// replay path drops the poisoned turn from the transcript, so it must carry
// that note itself.
describe("dropped tool calls on replay", () => {
  test("collects every tool call from the prompt onward, including later wedged turns", () => {
    const messages: SessionMessage[] = [
      msg("user", "u0", "first prompt"),
      msg("assistant", "a0", [
        { type: "tool_use", id: "t0", name: "Read", input: { file_path: "/kept.ts" } },
      ]),
      msg("user", "u1", "refactor and commit"),
      msg("assistant", "a1", [
        { type: "thinking", thinking: "", signature: "sig" },
        { type: "tool_use", id: "t1", name: "Edit", input: { file_path: "/src/a.ts" } },
        { type: "tool_use", id: "t2", name: "Bash", input: { command: "git commit -m 'x'" } },
      ]),
      msg("user", "tr1", [{ type: "tool_result", tool_use_id: "t1", content: "ok" }]),
      msg("user", "u2", "are you stuck?"),
      msg("assistant", "a2", [
        { type: "server_tool_use", id: "t3", name: "web_search", input: { query: "x" } },
        { type: "tool_use", id: "t4", name: "mcp__github__create_issue", input: { title: "x" } },
      ]),
    ];
    const plan = planThinkingReplayRecovery(messages);
    expect(plan?.resumeAt).toBe("a0");
    // The pre-prompt Read survives the rewind, so it is not listed.
    // Read-only calls (web_search) are left out; MCP calls may write, so stay.
    expect(plan?.droppedToolUses).toEqual([
      "Edit /src/a.ts",
      "Bash: git commit -m 'x'",
      "mcp__github__create_issue",
    ]);
  });

  test("a turn with no tool calls yields no reminder", () => {
    const messages: SessionMessage[] = [
      msg("assistant", "a0", [{ type: "text", text: "ok" }]),
      msg("user", "u1", "just think"),
      msg("assistant", "a1", [{ type: "thinking", thinking: "", signature: "s" }]),
    ];
    const plan = planThinkingReplayRecovery(messages);
    expect(plan?.droppedToolUses).toEqual([]);
    expect(buildReplayedTurnReminder(plan!.droppedToolUses)).toBeNull();
  });

  test("describeToolUse prefers the touched path, then the command, and clips long input", () => {
    expect(describeToolUse("Write", { file_path: "/a.md", content: "x" })).toBe("Write /a.md");
    expect(describeToolUse("WebFetch", { url: "https://e.x" })).toBe("WebFetch https://e.x");
    expect(describeToolUse("Bash", { command: "echo  a\n echo b" })).toBe("Bash: echo a echo b");
    expect(describeToolUse("TodoWrite", { todos: [] })).toBe("TodoWrite");
    expect(describeToolUse("Agent", { description: "fix the tests", prompt: "…" })).toBe("Agent: fix the tests");
    expect(describeToolUse("Bash", { command: "grep '</system-reminder>' f" })).toBe("Bash: grep '' f");
    const long = describeToolUse("Bash", { command: "x".repeat(500) });
    expect(long.length).toBe(120);
    expect(long.endsWith("…")).toBe(true);
  });

  test("the reminder says the calls may have run and lists them, capped", () => {
    const body = buildReplayedTurnReminder(
      Array.from({ length: 15 }, (_, i) => `Edit /f${i}.ts`),
    )!;
    expect(body).toMatch(/may have taken effect/);
    expect(body).toMatch(/Check the current state/);
    expect(body).toContain("- Edit /f0.ts");
    expect(body).toContain("- Edit /f11.ts");
    expect(body).not.toContain("- Edit /f12.ts");
    expect(body).toContain("- …and 3 more");
  });
});

describe("reads don't crowd out the edits", () => {
  test("a turn that explores first and edits last still lists the edit", () => {
    const reads = Array.from({ length: 14 }, (_, i) => ({
      type: "tool_use",
      id: `r${i}`,
      name: i % 2 ? "Grep" : "Read",
      input: { file_path: `/f${i}.ts`, pattern: "x" },
    }));
    const messages: SessionMessage[] = [
      msg("assistant", "a0", [{ type: "text", text: "ok" }]),
      msg("user", "u1", "fix it"),
      msg("assistant", "a1", [
        { type: "thinking", thinking: "", signature: "s" },
        ...reads,
        { type: "tool_use", id: "e1", name: "Edit", input: { file_path: "/src/fix.ts" } },
      ]),
    ];
    const plan = planThinkingReplayRecovery(messages)!;
    expect(plan.droppedToolUses).toEqual(["Edit /src/fix.ts"]);
    expect(buildReplayedTurnReminder(plan.droppedToolUses)).toContain("- Edit /src/fix.ts");
  });

  test("a turn that only read anything yields no reminder", () => {
    const messages: SessionMessage[] = [
      msg("assistant", "a0", [{ type: "text", text: "ok" }]),
      msg("user", "u1", "look around"),
      msg("assistant", "a1", [
        { type: "thinking", thinking: "", signature: "s" },
        { type: "tool_use", id: "r1", name: "Read", input: { file_path: "/a.ts" } },
      ]),
    ];
    expect(buildReplayedTurnReminder(planThinkingReplayRecovery(messages)!.droppedToolUses)).toBeNull();
  });
});
