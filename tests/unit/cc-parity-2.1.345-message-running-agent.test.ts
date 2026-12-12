/**
 * CC 2.1.345 — "[Claude Code on the web] Added a message box to a running
 * subagent's panel". `messageTaskMode` gates which task rows in the Activity
 * rail get a Message action: finished subagents (CC 2.1.319) and now running /
 * pending ones — but never workflows, shells, monitors or housekeeping tasks.
 */
import { describe, expect, it } from "vitest";
import { messageSubagentDraft, messageTaskMode, messageTaskTitle } from "@/lib/client/open-task";
import type { TaskStatus } from "@/lib/client/types";

describe("messageTaskMode", () => {
  it("offers Message on a running or pending subagent", () => {
    expect(messageTaskMode({ taskType: "local_agent", status: "running" })).toBe("running");
    expect(messageTaskMode({ taskType: "local_agent", status: "pending" })).toBe("running");
  });

  it("keeps the CC 2.1.319 finished-subagent Message", () => {
    for (const status of ["completed", "failed", "stopped", "killed"] as TaskStatus[]) {
      expect(messageTaskMode({ taskType: "local_agent", status })).toBe("finished");
    }
  });

  it("never offers Message on non-subagent tasks", () => {
    for (const taskType of ["local_workflow", "local_bash", "local_monitor", undefined]) {
      expect(messageTaskMode({ taskType, status: "running" })).toBeNull();
      expect(messageTaskMode({ taskType, status: "completed" })).toBeNull();
    }
  });

  it("skips housekeeping (skip_transcript) tasks and usage-limit holds", () => {
    expect(messageTaskMode({ taskType: "local_agent", status: "running", skipTranscript: true })).toBeNull();
    expect(messageTaskMode({ taskType: "local_agent", status: "paused" })).toBeNull();
  });
});

describe("messageTaskTitle", () => {
  it("tells the running case the message lands at the agent's next step", () => {
    expect(messageTaskTitle("running")).toMatch(/running subagent/);
    expect(messageTaskTitle("running")).toMatch(/next step/);
    expect(messageTaskTitle("running")).not.toMatch(/where it stopped/);
  });

  it("keeps the finished wording", () => {
    expect(messageTaskTitle("finished")).toMatch(/continues from where it stopped/);
  });
});

describe("messageSubagentDraft", () => {
  it("is the same SendMessage draft for running and finished agents", () => {
    expect(messageSubagentDraft("a1b2c3")).toBe("Use SendMessage to send agent a1b2c3 this message: ");
  });
});
