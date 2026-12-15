/**
 * CC 2.1.337 parity — "[VSCode] Fixed screen readers missing a waiting prompt
 * when you return to its session". The chat's live region now reads out the
 * prompt a session is waiting on; this pins the wording and the order.
 */
import { describe, expect, test } from "vitest";

import { waitingPromptAnnouncement } from "@/lib/shared/waiting-prompt-announcement";

describe("waitingPromptAnnouncement", () => {
  test("nothing pending → nothing to say", () => {
    expect(waitingPromptAnnouncement({})).toBeNull();
    expect(waitingPromptAnnouncement({ permission: null, ask: null, elicitation: null })).toBeNull();
  });

  test("a permission prompt names the tool, preferring its display name", () => {
    expect(waitingPromptAnnouncement({ permission: { requestId: "r1", toolName: "Bash" } })).toEqual({
      key: "permission:r1",
      message: "Claude is waiting for your permission to use Bash.",
    });
    expect(
      waitingPromptAnnouncement({ permission: { requestId: "r2", toolName: "mcp__gh__create_pr", displayName: "Create PR" } })
        ?.message,
    ).toBe("Claude is waiting for your permission to use Create PR.");
  });

  test("a question says how many answers it wants", () => {
    expect(waitingPromptAnnouncement({ ask: { requestId: "a1", questions: [{}] } })?.message).toBe(
      "Claude is waiting for your answer to a question.",
    );
    expect(waitingPromptAnnouncement({ ask: { requestId: "a2", questions: [{}, {}, {}] } })?.message).toBe(
      "Claude is waiting for your answers to 3 questions.",
    );
  });

  test("an MCP input request names its server", () => {
    expect(waitingPromptAnnouncement({ elicitation: { requestId: "e1", serverName: "linear" } })).toEqual({
      key: "elicitation:e1",
      message: "linear is waiting for your input.",
    });
  });

  test("a sign-in (URL) request says so", () => {
    expect(
      waitingPromptAnnouncement({ elicitation: { requestId: "e2", serverName: "github", mode: "url" } })?.message,
    ).toBe("github is waiting for you to sign in.");
  });

  test("a plan waiting for approval is announced", () => {
    expect(waitingPromptAnnouncement({ plan: { requestId: "p1" } })).toEqual({
      key: "plan:p1",
      message: "Claude is waiting for you to approve a plan.",
    });
  });

  test("the order follows what covers what on screen", () => {
    const all = {
      permission: { requestId: "r1", toolName: "Edit" },
      ask: { requestId: "a1", questions: [{}] },
      elicitation: { requestId: "e1", serverName: "linear" },
      plan: { requestId: "p1" },
    };
    expect(waitingPromptAnnouncement(all)?.key).toBe("permission:r1");
    // The MCP-input modal shows whenever there is no permission card, over
    // the inline question.
    expect(waitingPromptAnnouncement({ ...all, permission: null })?.key).toBe("elicitation:e1");
    expect(waitingPromptAnnouncement({ ...all, permission: null, elicitation: null })?.key).toBe("plan:p1");
    expect(waitingPromptAnnouncement({ ask: all.ask })?.key).toBe("ask:a1");
  });

  // CC 2.1.347 — a non-blocking ask (an action auto mode blocked, docked
  // above the message box after Claude finished) isn't something Claude is
  // waiting on: say what it is, and only when nothing else is up.
  test("a non-blocking permission ask is announced as blocked by auto mode", () => {
    expect(
      waitingPromptAnnouncement({ permission: { requestId: "nb1", toolName: "Bash", nonBlocking: true } }),
    ).toEqual({
      key: "permission:nb1",
      message: "Auto mode blocked Claude from using Bash. You can allow it above the message box.",
    });
  });

  test("a non-blocking permission ask yields to every prompt Claude is waiting on", () => {
    const nb = { requestId: "nb1", toolName: "Bash", nonBlocking: true as const };
    expect(
      waitingPromptAnnouncement({ permission: nb, elicitation: { requestId: "e1", serverName: "linear" } })?.key,
    ).toBe("elicitation:e1");
    expect(waitingPromptAnnouncement({ permission: nb, plan: { requestId: "p1" } })?.key).toBe("plan:p1");
    expect(waitingPromptAnnouncement({ permission: nb, ask: { requestId: "a1", questions: [{}] } })?.key).toBe("ask:a1");
  });
});
