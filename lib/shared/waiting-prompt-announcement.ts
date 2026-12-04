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
 * order matches what the chat shows first (permission card, then question,
 * then MCP input).
 */

export type WaitingPromptInput = {
  permission?: { requestId: string; toolName: string; displayName?: string } | null;
  ask?: { requestId: string; questions?: readonly unknown[] } | null;
  elicitation?: { requestId: string; serverName: string } | null;
};

export type WaitingPromptAnnouncement = {
  /** Stable per prompt, so the same prompt isn't read out twice. */
  key: string;
  message: string;
};

export function waitingPromptAnnouncement(p: WaitingPromptInput): WaitingPromptAnnouncement | null {
  if (p.permission) {
    const tool = (p.permission.displayName || p.permission.toolName || "a tool").trim();
    return {
      key: `permission:${p.permission.requestId}`,
      message: `Claude is waiting for your permission to use ${tool}.`,
    };
  }
  if (p.ask) {
    const n = p.ask.questions?.length ?? 1;
    return {
      key: `ask:${p.ask.requestId}`,
      message: n > 1 ? `Claude is waiting for your answers to ${n} questions.` : "Claude is waiting for your answer to a question.",
    };
  }
  if (p.elicitation) {
    return {
      key: `elicitation:${p.elicitation.requestId}`,
      message: `${p.elicitation.serverName} is waiting for your input.`,
    };
  }
  return null;
}
