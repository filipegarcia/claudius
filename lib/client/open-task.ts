import type { TaskInfo, TaskStatus } from "./types";

/**
 * CC 2.1.319 parity — "Earlier in this session" → Open: expand a finished
 * subagent's TaskBlock in the transcript and scroll to it. The rail and the
 * transcript are siblings with no shared state, so this is a window event the
 * matching `TaskBlock` (keyed by its Agent tool_use id) listens for.
 */
export const OPEN_TASK_EVENT = "claudius:open-task";

export type OpenTaskDetail = { toolUseId: string };

export function openTaskInTranscript(toolUseId: string): void {
  if (typeof window === "undefined" || !toolUseId) return;
  window.dispatchEvent(new CustomEvent<OpenTaskDetail>(OPEN_TASK_EVENT, { detail: { toolUseId } }));
}

/** The composer text "Message" drops in: the model then calls SendMessage. */
export function messageSubagentDraft(taskId: string): string {
  return `Use SendMessage to send agent ${taskId} this message: `;
}

/**
 * CC 2.1.345 — "Added a way to resume workflows that failed or that you
 * stopped: press p in /workflows. Agents that had finished don't run again."
 * The composer text the Workflow card's Resume drops in: the model re-invokes
 * Workflow with `resumeFromRunId` (same session only), and agent() calls that
 * finished in the prior run replay from its cache. `scriptPath` (the persisted
 * script) is passed when the launch ack named it.
 */
export function resumeWorkflowDraft({ runId, scriptPath }: { runId: string; scriptPath?: string }): string {
  const fields = [`resumeFromRunId: ${JSON.stringify(runId)}`];
  if (scriptPath) fields.push(`scriptPath: ${JSON.stringify(scriptPath)}`);
  return `Resume workflow run ${runId} with the Workflow tool (${fields.join(", ")}); agents that already finished replay from cache.`;
}

/** Ended runs CC's `p` resumes. Not `paused`: a usage-limit pause auto-resumes. */
const WORKFLOW_RESUMABLE = new Set<string>(["failed", "stopped", "killed"]);

/**
 * Whether a Workflow card offers Resume: the run ended without completing and
 * the launch ack named a local run id. A remote launch (`remote_agent`) has no
 * run id — its CCR session is the resume handle — so it never qualifies.
 */
export function canResumeWorkflow(w: {
  status: string;
  runId?: string;
  taskType?: TaskInfo["taskType"];
}): boolean {
  return !!w.runId && w.taskType !== "remote_agent" && WORKFLOW_RESUMABLE.has(w.status);
}

/**
 * Which "Message" affordance a task row gets, if any.
 *
 * - `"finished"` — a subagent in "Earlier in this session" (CC 2.1.319):
 *   SendMessage resumes it from its saved transcript.
 * - `"running"` — CC 2.1.345 "Added a message box to a running subagent's
 *   panel": SendMessage also reaches a live subagent (the Agent tool's `name`
 *   is addressable while it runs); the message is delivered at its next step.
 * - `null` — not messageable: only subagents (`local_agent`) take SendMessage,
 *   so workflows, shells and monitors don't; housekeeping (`skipTranscript`)
 *   tasks aren't the user's agents; a usage-limit-`paused` task is held.
 */
export type MessageTaskMode = "running" | "finished";

const MESSAGE_RUNNING = new Set<TaskStatus>(["running", "pending"]);
const MESSAGE_FINISHED = new Set<TaskStatus>(["completed", "failed", "stopped", "killed"]);

export function messageTaskMode(
  t: Pick<TaskInfo, "taskType" | "status" | "skipTranscript">,
): MessageTaskMode | null {
  if (t.taskType !== "local_agent" || t.skipTranscript === true) return null;
  if (MESSAGE_RUNNING.has(t.status)) return "running";
  if (MESSAGE_FINISHED.has(t.status)) return "finished";
  return null;
}

/** Tooltip for the Message button — says when the message lands. */
export function messageTaskTitle(mode: MessageTaskMode): string {
  return mode === "running"
    ? "Ask Claude to send this running subagent a message — delivered at its next step"
    : "Ask Claude to send this subagent a message — it continues from where it stopped";
}
