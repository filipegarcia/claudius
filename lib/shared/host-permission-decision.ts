import type { PermissionResult } from "@anthropic-ai/claude-agent-sdk";

/**
 * SDK 0.3.336 — `decisionClassification: "config"` marks a permission answer
 * the host decided by itself (a mode, a policy, a rule) with nobody asked. The
 * CLI then records that no person answered the call, so an auto-allow no
 * longer counts as proof a person is present. Without it the CLI infers
 * "user_temporary" / "user_reject", misreporting our automatic answers as user
 * clicks. Use for Claudius's own non-interactive allow/deny decisions only —
 * never for answers a user gave on a card.
 */
export function hostDecided(
  result: { behavior: "allow"; updatedInput: Record<string, unknown> } | { behavior: "deny"; message: string },
): PermissionResult {
  return { ...result, decisionClassification: "config" };
}
