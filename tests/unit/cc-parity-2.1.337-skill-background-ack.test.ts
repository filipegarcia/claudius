import { describe, expect, test } from "vitest";
import {
  isBackgroundedToolUse,
  isSkillBackgroundAck,
  reconcileTasksOnToolResult,
  seedTaskStatus,
} from "@/lib/client/task-status";
import type { DisplayBlock, TaskInfo } from "@/lib/client/types";

// CC 2.1.337 — "Run in background" for a running skill. Strings below are the
// engine's own `mapToolResultToToolResultBlockParam` output for a forked skill
// (bundled claude-agent-sdk-darwin-arm64 2.1.337):
//   background: `Skill "${name}" launched (forked execution, running in the background). ${result}`
//   foreground: `Skill "${name}" completed (forked execution). Result: ${result}`
// optionally prefixed by a `${toolsUsedLine} ` line.
const ACK = 'Skill "slowcheck" launched (forked execution, running in the background). Agent id: a1b2';
const ACK_WITH_TOOLS = `Used Bash, Read ${ACK}`;
const DONE = 'Skill "slowcheck" completed (forked execution). Result: slowcheck-done';

type ToolUseBlock = Extract<DisplayBlock, { kind: "tool_use" }>;
function skillBlock(result?: string): ToolUseBlock {
  return {
    kind: "tool_use",
    id: "toolu_skill",
    name: "Skill",
    input: { skill: "slowcheck" },
    ...(result !== undefined ? { result: { content: result } } : {}),
  };
}

describe("isSkillBackgroundAck", () => {
  test("matches the engine's background ack, with or without a tools-used prefix", () => {
    expect(isSkillBackgroundAck(ACK)).toBe(true);
    expect(isSkillBackgroundAck(ACK_WITH_TOOLS)).toBe(true);
  });

  test("a forked skill that finished in the foreground is not an ack", () => {
    expect(isSkillBackgroundAck(DONE)).toBe(false);
    // ...even when its own result quotes the ack text.
    expect(isSkillBackgroundAck(`${DONE} and then ${ACK}`)).toBe(false);
  });

  test("inline skill results and empty text are not acks", () => {
    expect(isSkillBackgroundAck("Launching skill: slowcheck")).toBe(false);
    expect(isSkillBackgroundAck("")).toBe(false);
    expect(isSkillBackgroundAck(undefined)).toBe(false);
  });
});

describe("a backgrounded Skill's ack does not settle its task", () => {
  const running: Record<string, TaskInfo> = {
    t1: { taskId: "t1", toolUseId: "toolu_skill", description: "slowcheck", status: "running" } as TaskInfo,
  };

  test("isBackgroundedToolUse reads the result text passed in, or the block's own result", () => {
    expect(isBackgroundedToolUse(skillBlock(), ACK)).toBe(true);
    expect(isBackgroundedToolUse(skillBlock(ACK))).toBe(true);
    expect(isBackgroundedToolUse(skillBlock(), DONE)).toBe(false);
    // Only Skill rows: another tool echoing the phrase is not backgrounded.
    expect(isBackgroundedToolUse({ ...skillBlock(), name: "Bash" }, ACK)).toBe(false);
    // A Skill nested in a subagent: the main-transcript lookup finds no block.
    expect(isBackgroundedToolUse(null, ACK)).toBe(true);
    expect(isBackgroundedToolUse(null, DONE)).toBe(false);
    expect(isBackgroundedToolUse(null)).toBe(false);
  });

  test("reconcile leaves the forked task running on the ack, and settles it on a foreground result", () => {
    const onAck = reconcileTasksOnToolResult(running, "toolu_skill", false, isBackgroundedToolUse(skillBlock(), ACK));
    expect(onAck.t1.status).toBe("running");
    const onDone = reconcileTasksOnToolResult(running, "toolu_skill", false, isBackgroundedToolUse(skillBlock(), DONE));
    expect(onDone.t1.status).not.toBe("running");
  });

  test("a task_started that lands after the ack seeds running, not done", () => {
    expect(seedTaskStatus(skillBlock(ACK))).toBe("running");
    expect(seedTaskStatus(skillBlock(DONE))).not.toBe("running");
  });
});
