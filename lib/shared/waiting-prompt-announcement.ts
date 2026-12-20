/**
 * CC 2.1.337 parity — "[VSCode] Fixed screen readers missing a waiting prompt
 * when you return to its session".
 *
 * Claudius's permission, question and MCP-input cards don't take focus (an
 * Enter meant for a composer draft must not answer them unseen), and the
 * chat's polite live region only ever said "Message queued.". So a screen
 * reader user who switched back to a session blocked on a prompt — or was
 * already on it when one arrived — heard nothing. The chat now reads out one
 * line for the prompt the session is waiting on.
 *
 * Pure so the wording and the "which prompt" order are unit-testable; the
 * order matches what covers what on screen: the permission card, then the
 * MCP-input modal (shown whenever no permission card is), then plan
 * approval, then the question inline in the transcript.
 */

export type WaitingPromptInput = {
  /**
   * CC 2.1.347 — `nonBlocking`: an action auto mode blocked, offered (docked
   * above the message box) after Claude finished without it. Claude isn't
   * waiting on it, so it's announced as such and only when no other prompt
   * is up.
   */
  permission?: { requestId: string; toolName: string; displayName?: string; nonBlocking?: true } | null;
  ask?: { requestId: string; questions?: readonly unknown[] } | null;
  elicitation?: { requestId: string; serverName: string; mode?: "form" | "url" } | null;
  plan?: { requestId: string } | null;
};

export type WaitingPromptAnnouncement = {
  /** Stable per prompt, so the same prompt isn't read out twice. */
  key: string;
  message: string;
};

export function waitingPromptAnnouncement(p: WaitingPromptInput): WaitingPromptAnnouncement | null {
  if (p.permission && !p.permission.nonBlocking) {
    const tool = (p.permission.displayName || p.permission.toolName || "a tool").trim();
    return {
      key: `permission:${p.permission.requestId}`,
      message: `Claude is waiting for your permission to use ${tool}.`,
    };
  }
  if (p.elicitation) {
    // Same split as the notification for this prompt (notification-bus).
    return {
      key: `elicitation:${p.elicitation.requestId}`,
      message:
        p.elicitation.mode === "url"
          ? `${p.elicitation.serverName} is waiting for you to sign in.`
          : `${p.elicitation.serverName} is waiting for your input.`,
    };
  }
  if (p.plan) {
    return { key: `plan:${p.plan.requestId}`, message: "Claude is waiting for you to approve a plan." };
  }
  if (p.ask) {
    const n = p.ask.questions?.length ?? 1;
    return {
      key: `ask:${p.ask.requestId}`,
      message: n > 1 ? `Claude is waiting for your answers to ${n} questions.` : "Claude is waiting for your answer to a question.",
    };
  }
  if (p.permission?.nonBlocking) {
    // CC 2.1.347 — ranked last: the prompts above stall Claude; this doesn't.
    const tool = (p.permission.displayName || p.permission.toolName || "a tool").trim();
    return {
      key: `permission:${p.permission.requestId}`,
      message: `Auto mode blocked Claude from using ${tool}. You can allow it above the message box.`,
    };
  }
  return null;
}
