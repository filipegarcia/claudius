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
 * ahead of the workspace default.
 */

/** The state-bag patch recording the agent a forked session should run as. */
export function forkAgentRecord(agent: string): { agent: string } {
  return { agent };
}

/** Read a record written by {@link forkAgentRecord} back out of a state bag. */
export function readForkAgentRecord(state: Record<string, unknown>): string | undefined {
  const agent = state.agent;
  return typeof agent === "string" && agent.trim() ? agent : undefined;
}

/**
 * The agent a resumed session should run as. Precedence: an agent the
 * request names explicitly > the agent recorded for the session (carried
 * across `/fork`) > the workspace default.
 */
export function pickResumeAgent(opts: {
  requested: string | undefined;
  recorded: string | undefined;
  fallback: string | undefined;
}): string | undefined {
  return opts.requested ?? opts.recorded ?? opts.fallback;
}
