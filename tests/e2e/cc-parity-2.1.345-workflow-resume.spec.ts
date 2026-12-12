/**
 * CC 2.1.345 parity — "Added a way to resume workflows that failed or that you
 * stopped: press p in /workflows. Agents that had finished don't run again".
 * Claudius's workflow view is the inline Workflow card: an ended run (failed /
 * stopped / killed) whose launch ack named a run id now carries a Resume
 * button. It prefills the composer with a `resumeFromRunId` request (it does
 * not send); finished agents replay from the prior run's cache.
 *
 * The stream is replayed from fixtures: the Workflow tool_use, its launch ack
 * in the REAL text form ("Run ID: …", "Script file: …" — the transcript keeps
 * text, not the JSON WorkflowOutput), then task_started + a terminal
 * task_notification. A completed run in the same transcript gets no Resume.
 *
 * Screenshot: docs/cc-parity/2.1.346/workflow-resume.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.346");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-0002345wfres";
const NOW = Date.now();
const SCRIPT_DIR = "/Users/dev/.claude/projects/-Users-dev-app/sess-1/workflows/scripts";

const SCRIPT = `export const meta = {
  name: "dep-audit",
  description: "Audit every package for outdated or vulnerable dependencies",
  phases: [{ title: "Scan" }, { title: "Triage" }, { title: "Report" }],
};
await agent("scan");`;

const DONE_SCRIPT = `export const meta = { name: "changelog", description: "Draft the changelog" };
await agent("draft");`;

function launchAck(runId: string, taskId: string, script: string): string {
  return [
    `Workflow launched in background. Task ID: ${taskId}`,
    "Summary: Audit every package",
    `Transcript dir: /Users/dev/.claude/projects/-Users-dev-app/sess-1/subagents/workflows/${runId}`,
    `Script file: ${script}`,
    `(Edit this file with Write/Edit and re-invoke Workflow with {scriptPath: "${script}"} to iterate without resending the script.)`,
    `Run ID: ${runId}`,
    `To resume after editing the script: Workflow({scriptPath: "${script}", resumeFromRunId: "${runId}"}) — completed agents return cached results.`,
    "",
    "You will be notified when it completes. Use /workflows to watch live progress.",
  ].join("\n");
}

function workflowRun(opts: {
  n: number;
  toolUseId: string;
  taskId: string;
  runId: string;
  script: string;
  status: "failed" | "stopped" | "completed";
  summary: string;
}): SdkEvent[] {
  const scriptPath = `${SCRIPT_DIR}/${opts.runId}.js`;
  const at = NOW + opts.n * 100;
  return [
    {
      type: "sdk",
      at,
      message: {
        type: "assistant",
        uuid: `a-${opts.n}`,
        parent_tool_use_id: null,
        message: {
          id: `msg_${opts.n}`,
          model: "claude-sonnet-5-5",
          content: [
            { type: "text", text: opts.n === 1 ? "Starting the audit workflow." : "And the changelog workflow." },
            { type: "tool_use", id: opts.toolUseId, name: "Workflow", input: { script: opts.script } },
          ],
          usage: { input_tokens: 40, output_tokens: 20 },
        },
      },
    },
    {
      type: "sdk",
      at: at + 1,
      message: {
        type: "user",
        uuid: `r-${opts.n}`,
        parent_tool_use_id: null,
        message: {
          role: "user",
          content: [
            {
              type: "tool_result",
              tool_use_id: opts.toolUseId,
              content: launchAck(opts.runId, opts.taskId, scriptPath),
              is_error: false,
            },
          ],
        },
        tool_use_result: {
          status: "async_launched",
          taskId: opts.taskId,
          taskType: "local_workflow",
          runId: opts.runId,
          scriptPath,
        },
      },
    },
    {
      type: "sdk",
      at: at + 2,
      message: {
        type: "system",
        subtype: "task_started",
        uuid: `ts-${opts.n}`,
        task_id: opts.taskId,
        tool_use_id: opts.toolUseId,
        description: opts.summary,
        task_type: "local_workflow",
        is_backgrounded: true,
      },
    },
    {
      type: "sdk",
      at: at + 50,
      message: {
        type: "system",
        subtype: "task_notification",
        uuid: `tn-${opts.n}`,
        task_id: opts.taskId,
        tool_use_id: opts.toolUseId,
        status: opts.status,
        task_type: "local_workflow",
        summary: opts.summary,
      },
    },
  ];
}

const FAILED_RUN = "wf_7d1e09ab-c42";

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  initEvent("sys-init-0"),
  userText("u-0", "Run the dependency audit workflow, then draft the changelog"),
  ...workflowRun({
    n: 1,
    toolUseId: "toolu_wf_failed",
    taskId: "wf-task-1",
    runId: FAILED_RUN,
    script: SCRIPT,
    status: "failed",
    summary: "Triage agent hit an API error",
  }),
  ...workflowRun({
    n: 2,
    toolUseId: "toolu_wf_done",
    taskId: "wf-task-2",
    runId: "wf_00c0ffee-001",
    script: DONE_SCRIPT,
    status: "completed",
    summary: "Changelog drafted",
  }),
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await activateClaudiusWorkspace(page);
});

test("a failed workflow card offers Resume, which drafts a resumeFromRunId request", async ({ page }) => {
  test.setTimeout(90_000);
  await mockChatBackend(page, FAKE_SESSION_ID, EVENTS);
  await page.goto("/");

  const cards = page.getByTestId("workflow-block");
  await expect(cards).toHaveCount(2, { timeout: 30_000 });
  const failed = cards.nth(0);
  const done = cards.nth(1);
  await expect(failed).toHaveAttribute("data-workflow-status", "failed");
  await expect(done).toHaveAttribute("data-workflow-status", "completed");

  // Resume on the failed run only; the completed run has nothing to resume.
  const resume = failed.getByTestId("workflow-resume");
  await expect(resume).toBeVisible();
  await expect(resume).toHaveAttribute("title", /finished replay from cache/);
  await expect(resume).toHaveAccessibleName(`Resume workflow run ${FAILED_RUN}`);
  await expect(done.getByTestId("workflow-resume")).toHaveCount(0);

  // The run id parsed from the text ack also shows in the expanded card.
  const toggle = failed.getByRole("button", { name: /dep-audit/ });
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await expect(failed).toContainText(`run: ${FAILED_RUN}`);
  // Collapse again: Resume lives on the header, usable on the one-liner too.
  await toggle.click();
  await expect(failed).toHaveAttribute("data-open", "0");

  await resume.click();
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toHaveValue(
    `Resume workflow run ${FAILED_RUN} with the Workflow tool (resumeFromRunId: "${FAILED_RUN}", scriptPath: "${SCRIPT_DIR}/${FAILED_RUN}.js"); agents that already finished replay from cache.`,
  );
  // Prefilled and focused, not sent.
  await expect(composer).toBeFocused();
  await expect(page.getByTestId("workflow-block")).toHaveCount(2);

  await resume.hover();
  await page.waitForTimeout(300);
  await page.screenshot({ path: resolve(SHOTS_DIR, "workflow-resume.png"), fullPage: false });
});

test("a stopped workflow card also offers Resume", async ({ page }) => {
  test.setTimeout(90_000);
  await mockChatBackend(page, FAKE_SESSION_ID, [
    { type: "ready", sessionId: FAKE_SESSION_ID },
    initEvent("sys-init-0"),
    ...workflowRun({
      n: 1,
      toolUseId: "toolu_wf_stopped",
      taskId: "wf-task-3",
      runId: "wf_5top-9ed",
      script: SCRIPT,
      status: "stopped",
      summary: "Stopped by user",
    }),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");

  const card = page.getByTestId("workflow-block");
  await expect(card).toHaveAttribute("data-workflow-status", "stopped", { timeout: 30_000 });
  await card.getByTestId("workflow-resume").click();
  await expect(page.getByTestId("prompt-input")).toHaveValue(/resumeFromRunId: "wf_5top-9ed"/);
});
