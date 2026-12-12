/**
 * CC 2.1.345 — "Added a way to resume workflows that failed or that you
 * stopped: press p in /workflows. Agents that had finished don't run again."
 * Claudius's analog: a Resume button on the Workflow card that prefills a
 * resumeFromRunId request. Covers the launch-ack parser (the real text form
 * and the JSON form), the visibility predicate and the draft text.
 */
import { describe, expect, it } from "vitest";
import { canResumeWorkflow, resumeWorkflowDraft } from "@/lib/client/open-task";
import { parseWorkflowLaunch } from "@/lib/shared/workflow-launch";

// Recorded from a real session's Workflow tool_result content (paths trimmed).
const REAL_ACK = [
  "Workflow launched in background. Task ID: wvy3gtvw8",
  "Summary: Read-only audit of bucket-B candidates",
  "Transcript dir: /Users/u/.claude/projects/p/s/subagents/workflows/wf_cb23a221-d22",
  "Script file: /Users/u/.claude/projects/p/s/workflows/scripts/audit-wf_cb23a221-d22.js",
  '(Edit this file with Write/Edit and re-invoke Workflow with {scriptPath: "/Users/u/.claude/projects/p/s/workflows/scripts/audit-wf_cb23a221-d22.js"} to iterate without resending the script.)',
  "Run ID: wf_cb23a221-d22",
  'To resume after editing the script: Workflow({scriptPath: "/x.js", resumeFromRunId: "wf_cb23a221-d22"}) — completed agents return cached results.',
  "",
  "You will be notified when it completes. Use /workflows to watch live progress.",
].join("\n");

describe("parseWorkflowLaunch", () => {
  it("reads run id, script and transcript dir from the real text ack", () => {
    expect(parseWorkflowLaunch(REAL_ACK)).toEqual({
      runId: "wf_cb23a221-d22",
      scriptPath: "/Users/u/.claude/projects/p/s/workflows/scripts/audit-wf_cb23a221-d22.js",
      transcriptDir: "/Users/u/.claude/projects/p/s/subagents/workflows/wf_cb23a221-d22",
    });
  });

  it("reads the JSON WorkflowOutput form", () => {
    const json = JSON.stringify({
      status: "async_launched",
      taskId: "t1",
      runId: "wf_abc",
      scriptPath: "/s/a b.js",
      transcriptDir: "/t",
    });
    expect(parseWorkflowLaunch(json)).toEqual({ runId: "wf_abc", scriptPath: "/s/a b.js", transcriptDir: "/t" });
  });

  it("keeps a script path with spaces whole in the text form", () => {
    expect(parseWorkflowLaunch("Script file: /my dir/x.js\nRun ID: wf_1").scriptPath).toBe("/my dir/x.js");
  });

  it("has no run id for a remote launch or an empty/garbage result", () => {
    const remote = JSON.stringify({ status: "remote_launched", taskId: "r1", sessionUrl: "https://x" });
    expect(parseWorkflowLaunch(remote).runId).toBeUndefined();
    expect(parseWorkflowLaunch("Workflow launched remotely: https://x").runId).toBeUndefined();
    expect(parseWorkflowLaunch(undefined)).toEqual({});
    expect(parseWorkflowLaunch("")).toEqual({});
    expect(parseWorkflowLaunch("null").runId).toBeUndefined();
  });
});

describe("canResumeWorkflow", () => {
  it("offers Resume for failed, stopped and killed runs with a run id", () => {
    for (const status of ["failed", "stopped", "killed"]) {
      expect(canResumeWorkflow({ status, runId: "wf_1", taskType: "local_workflow" })).toBe(true);
    }
  });

  it("not for live, paused or completed runs", () => {
    for (const status of ["pending", "running", "paused", "completed"]) {
      expect(canResumeWorkflow({ status, runId: "wf_1" })).toBe(false);
    }
  });

  it("not without a run id, nor for a remote launch", () => {
    expect(canResumeWorkflow({ status: "failed" })).toBe(false);
    expect(canResumeWorkflow({ status: "failed", runId: "" })).toBe(false);
    expect(canResumeWorkflow({ status: "stopped", runId: "wf_1", taskType: "remote_agent" })).toBe(false);
  });
});

describe("resumeWorkflowDraft", () => {
  it("names the run, resumeFromRunId and the script path", () => {
    expect(resumeWorkflowDraft({ runId: "wf_1", scriptPath: "/s/x.js" })).toBe(
      'Resume workflow run wf_1 with the Workflow tool (resumeFromRunId: "wf_1", scriptPath: "/s/x.js"); agents that already finished replay from cache.',
    );
  });

  it("omits scriptPath when unknown", () => {
    expect(resumeWorkflowDraft({ runId: "wf_1" })).toBe(
      'Resume workflow run wf_1 with the Workflow tool (resumeFromRunId: "wf_1"); agents that already finished replay from cache.',
    );
  });

  it("escapes quotes in a script path", () => {
    expect(resumeWorkflowDraft({ runId: "wf_1", scriptPath: '/a"b.js' })).toContain('scriptPath: "/a\\"b.js"');
  });
});
