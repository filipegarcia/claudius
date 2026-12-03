import { describe, expect, test } from "vitest";
import { HOOK_ASK_REASON_MAX, worktreeRemovalAsk } from "@/lib/shared/hook-ask";

/**
 * CC 2.1.336 — "[VSCode] Improved permission prompts to warn before a worktree
 * removal discards work". The engine's warning rides `decisionReason` with
 * `decisionReasonType: "other"` on an `ExitWorktree` remove ask.
 */
const REMOVE = { action: "remove", discard_changes: true };

describe("worktreeRemovalAsk", () => {
  test("a removal with the engine's reason carries it, ANSI-stripped", () => {
    expect(
      worktreeRemovalAsk("ExitWorktree", REMOVE, "\u001b[33mWorktree has 3 uncommitted files\u001b[0m", "other"),
    ).toEqual({ reason: "Worktree has 3 uncommitted files" });
  });
  test("a removal without a usable reason still warns", () => {
    expect(worktreeRemovalAsk("ExitWorktree", REMOVE, undefined, "other")).toEqual({});
    expect(worktreeRemovalAsk("ExitWorktree", REMOVE, "  ", "other")).toEqual({});
    expect(worktreeRemovalAsk("ExitWorktree", REMOVE, "x", "mode")).toEqual({});
  });
  test("keep, a removal that discards nothing, other tools and malformed input get no warning", () => {
    expect(worktreeRemovalAsk("ExitWorktree", { action: "keep" }, "x", "other")).toBeUndefined();
    expect(worktreeRemovalAsk("ExitWorktree", { action: "remove" }, "x", "other")).toBeUndefined();
    expect(worktreeRemovalAsk("ExitWorktree", { action: "remove", discard_changes: false }, "x", "other")).toBeUndefined();
    expect(worktreeRemovalAsk("Bash", REMOVE, "x", "other")).toBeUndefined();
    expect(worktreeRemovalAsk("ExitWorktree", null, "x", "other")).toBeUndefined();
  });
  test("long reasons are capped", () => {
    const r = worktreeRemovalAsk("ExitWorktree", REMOVE, "y".repeat(5000), "other");
    expect(r?.reason?.length).toBe(HOOK_ASK_REASON_MAX);
  });
});
