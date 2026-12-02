/**
 * CC 2.1.334 parity — "Fixed a branch made with /branch under --agent losing
 * the agent when resumed."
 *
 * Claudius's `/fork` copies the transcript with the SDK's `forkSession`,
 * which records nothing about the main-thread agent. The fork is then opened
 * via `POST /api/sessions { resume }`, which took the agent only from the
 * request or the workspace default — so an agent picked for the source
 * session (StatusLine AgentPicker, `Session.agent`) was dropped on the fork.
 *
 * The fork route now records the source's agent in the fork's state bag
 * (`mergeSessionState`, key `agent`), and every resume path reads it back
 * ahead of the workspace default. `Session.setAgent` keeps the record current
 * (like the permission-mode record), so switching or clearing the agent
 * inside a session survives a reap/resume too. A cleared agent is recorded as
 * `null`, which beats the workspace default — the user turned it off.
 */

/**
 * The state-bag patch recording the agent a session should resume as;
 * `null` records that the user cleared it.
 */
export function forkAgentRecord(agent: string | null): { agent: string | null } {
  return { agent: agent && agent.trim() ? agent : null };
}

/**
 * Read a record written by {@link forkAgentRecord} back out of a state bag:
 * the agent name, `null` when it was explicitly cleared, or `undefined` when
 * nothing (valid) was recorded.
 */
export function readForkAgentRecord(state: Record<string, unknown>): string | null | undefined {
  const agent = state.agent;
  if (agent === null) return null;
  return typeof agent === "string" && agent.trim() ? agent : undefined;
}

/**
 * The agent a resumed session should run as. Precedence: an agent the
 * request names explicitly > the agent recorded for the session (carried
 * across `/fork`) > the workspace default.
 */
export function pickResumeAgent(opts: {
  requested: string | undefined;
  recorded: string | null | undefined;
  fallback: string | undefined;
}): string | undefined {
  if (opts.requested !== undefined) return opts.requested;
  // Explicitly cleared: don't fall back to the workspace default.
  if (opts.recorded === null) return undefined;
  return opts.recorded ?? opts.fallback;
}
