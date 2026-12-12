/**
 * CC 2.1.345 — "[Claude Code on the web] Added a message box to a running
 * subagent's panel". `messageTaskMode` gates which task rows in the Activity
 * rail get a Message action: finished subagents (CC 2.1.319) and now running /
 * pending ones — but never workflows, shells, monitors or housekeeping tasks.
 * A live subagent is "running" (backgrounded: reached at its next step) or
 * "foreground" (Claude's turn is blocked on it: only Send now delivers early).
 */
import { describe, expect, it } from "vitest";
import { messageSubagentDraft, messageTaskMode, messageTaskTitle } from "@/lib/client/open-task";
import type { TaskStatus } from "@/lib/client/types";

describe("messageTaskMode", () => {
  it("offers the next-step Message on a running or pending backgrounded subagent", () => {
    expect(messageTaskMode({ taskType: "local_agent", status: "running", isBackgrounded: true })).toBe("running");
    expect(messageTaskMode({ taskType: "local_agent", status: "pending", isBackgrounded: true })).toBe("running");
  });

  it("marks a running or pending foreground subagent (Claude's turn is blocked on it)", () => {
    for (const isBackgrounded of [undefined, false]) {
      expect(messageTaskMode({ taskType: "local_agent", status: "running", isBackgrounded })).toBe("foreground");
      expect(messageTaskMode({ taskType: "local_agent", status: "pending", isBackgrounded })).toBe("foreground");
    }
  });

  it("keeps the CC 2.1.319 finished-subagent Message", () => {
    for (const status of ["completed", "failed", "stopped", "killed"] as TaskStatus[]) {
      expect(messageTaskMode({ taskType: "local_agent", status })).toBe("finished");
      expect(messageTaskMode({ taskType: "local_agent", status, isBackgrounded: true })).toBe("finished");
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
    expect(messageTaskMode({ taskType: "local_agent", status: "paused", isBackgrounded: true })).toBeNull();
    expect(
      messageTaskMode({ taskType: "local_agent", status: "running", isBackgrounded: true, skipTranscript: true }),
    ).toBeNull();
  });
});

describe("messageTaskTitle", () => {
  it("tells the backgrounded case the message lands at the agent's next step", () => {
    expect(messageTaskTitle("running")).toMatch(/background subagent/);
    expect(messageTaskTitle("running")).toMatch(/next step/);
    expect(messageTaskTitle("running")).not.toMatch(/where it stopped/);
  });

  it("tells the foreground case a normal send waits, and points at Send now", () => {
    const title = messageTaskTitle("foreground");
    expect(title).toMatch(/after it finishes/);
    expect(title).toMatch(/Send now \(Ctrl\+Enter\)/);
    expect(title).toMatch(/while the subagent works/);
    expect(title).not.toMatch(/next step/);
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
