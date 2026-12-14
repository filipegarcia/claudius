/**
 * Read the Workflow tool's launch ack (`WorkflowOutput`) out of a transcript
 * tool_result.
 *
 * The structured `WorkflowOutput` object only rides on the wrapper message's
 * `tool_use_result` sibling; the tool_result `content` the transcript keeps is
 * the model-facing TEXT form, recorded from a real session as:
 *
 *   Workflow launched in background. Task ID: wvy3gtvw8
 *   Summary: …
 *   Transcript dir: /…/subagents/workflows/wf_cb23a221-d22
 *   Script file: /…/workflows/scripts/audit-wf_cb23a221-d22.js
 *   (Edit this file with Write/Edit and re-invoke Workflow with {scriptPath: …})
 *   Run ID: wf_cb23a221-d22
 *   To resume after editing the script: Workflow({scriptPath: …, resumeFromRunId: …}) — …
 *
 * So this tries JSON first (fixtures, the dev galleries) and falls back to
 * those labelled lines. A remote launch (`remote_launched`) carries no run id
 * — the CCR session URL is its resume handle — so `runId` stays undefined.
 * Never throws.
 */

export type WorkflowLaunch = {
  runId?: string;
  scriptPath?: string;
  transcriptDir?: string;
};

function str(v: unknown): string | undefined {
  return typeof v === "string" && v.trim() ? v.trim() : undefined;
}

/** First `Label: value` line's value (to end of line), trimmed. */
function line(content: string, label: string): string | undefined {
  for (const raw of content.split("\n")) {
    const l = raw.trim();
    if (l.startsWith(label)) return str(l.slice(label.length));
  }
  return undefined;
}

export function parseWorkflowLaunch(content: string | undefined): WorkflowLaunch {
  if (!content) return {};
  try {
    const o: unknown = JSON.parse(content);
    if (o && typeof o === "object") {
      const r = o as Record<string, unknown>;
      return {
        runId: str(r.runId),
        scriptPath: str(r.scriptPath),
        transcriptDir: str(r.transcriptDir),
      };
    }
  } catch {
    // Not JSON — the real text form; parsed below.
  }
  // `Run ID:` is a bare token; paths run to end of line (they may hold spaces).
  const runId = line(content, "Run ID:")?.split(/\s/)[0];
  return {
    runId: runId || undefined,
    scriptPath: line(content, "Script file:"),
    transcriptDir: line(content, "Transcript dir:"),
  };
}
