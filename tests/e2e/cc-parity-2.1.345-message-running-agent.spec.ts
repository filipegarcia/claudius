/**
 * CC 2.1.345 parity — "[Claude Code on the web] Added a message box to a
 * running subagent's panel". Claudius's task list is the Activity rail: a
 * running subagent (`local_agent`) row now carries a Message action next to
 * Stop (before, only finished subagents under "Earlier in this session" had
 * one). It prefills the composer with a SendMessage request. A backgrounded
 * agent (`task_started.is_backgrounded`) gets it at its next step; a
 * foreground one blocks Claude's turn inside the Agent tool call, so its
 * tooltip says a normal send waits and points at Send now (Ctrl+Enter). A
 * running workflow row (not a SendMessage target) keeps Stop only.
 *
 * The stream is replayed from fixtures (Agent tool_use + task_started with no
 * terminal notification), so no real agent runs.
 *
 * Screenshot: docs/cc-parity/2.1.346/message-running-agent.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.346");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-0002345msgra";
const AGENT_TASK_ID = "a7c41e9";
const FOREGROUND_TASK_ID = "f3d82b0";
const WORKFLOW_TASK_ID = "wf-9b21";
const NOW = Date.now();

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  initEvent("sys-init-0"),
  userText("u-0", "Audit the auth module while the nightly workflow runs"),
  {
    type: "sdk",
    at: NOW + 10,
    message: {
      type: "assistant",
      uuid: "a-1",
      parent_tool_use_id: null,
      message: {
        id: "msg_1",
        model: "claude-sonnet-5-5",
        content: [
          { type: "text", text: "I'll hand the audit to a subagent." },
          {
            type: "tool_use",
            id: "toolu_running_agent",
            name: "Agent",
            input: {
              description: "Audit auth module",
              prompt: "Please audit the auth module",
              subagent_type: "general-purpose",
              run_in_background: true,
            },
          },
          {
            type: "tool_use",
            id: "toolu_foreground_agent",
            name: "Agent",
            input: { description: "Scan logging config", prompt: "Scan the logging config", subagent_type: "general-purpose" },
          },
        ],
        usage: { input_tokens: 40, output_tokens: 20 },
      },
    },
  },
  {
    type: "sdk",
    at: NOW + 11,
    message: {
      type: "system",
      subtype: "task_started",
      uuid: "ts-agent",
      task_id: AGENT_TASK_ID,
      tool_use_id: "toolu_running_agent",
      description: "Audit auth module",
      task_type: "local_agent",
      is_backgrounded: true,
    },
  },
  {
    type: "sdk",
    at: NOW + 11,
    message: {
      type: "system",
      subtype: "task_started",
      uuid: "ts-foreground",
      task_id: FOREGROUND_TASK_ID,
      tool_use_id: "toolu_foreground_agent",
      description: "Scan logging config",
      task_type: "local_agent",
    },
  },
  {
    type: "sdk",
    at: NOW + 12,
    message: {
      type: "system",
      subtype: "task_started",
      uuid: "ts-workflow",
      task_id: WORKFLOW_TASK_ID,
      description: "Nightly dependency sweep",
      task_type: "local_workflow",
      workflow_name: "nightly-sweep",
    },
  },
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await activateClaudiusWorkspace(page);
});

test("a running subagent row has a Message action that drafts a SendMessage", async ({ page }) => {
  test.setTimeout(90_000);
  await mockChatBackend(page, FAKE_SESSION_ID, EVENTS);
  await page.goto("/");

  const tasks = page.locator("#activity-tasks");
  await expect(tasks).toBeVisible({ timeout: 30_000 });
  const agentRow = tasks.locator("li", { hasText: "Audit auth module" });
  const foregroundRow = tasks.locator("li", { hasText: "Scan logging config" });
  const workflowRow = tasks.locator("li", { hasText: "Nightly dependency sweep" });
  await expect(agentRow.getByTestId("task-status")).toHaveText(/running/);
  await expect(foregroundRow.getByTestId("task-status")).toHaveText(/running/);
  await expect(workflowRow).toBeVisible();

  // Message sits next to Stop on the running backgrounded subagent…
  const message = agentRow.getByTestId("task-message");
  await expect(message).toBeVisible();
  await expect(message).toHaveAttribute("title", /background subagent.*next step/);
  await expect(agentRow.getByRole("button", { name: "Message this subagent" })).toBeVisible();
  await expect(agentRow.getByRole("button", { name: "Stop this task" })).toBeVisible();
  // …and on a foreground one, whose tooltip is honest that Claude's turn is
  // blocked on it: a normal send lands after it finishes; Send now doesn't wait.
  const foregroundMessage = foregroundRow.getByTestId("task-message");
  await expect(foregroundMessage).toBeVisible();
  await expect(foregroundMessage).toHaveAttribute("title", /after it finishes.*Send now \(Ctrl\+Enter\)/);
  await expect(foregroundMessage).not.toHaveAttribute("title", /next step/);
  // …but not on a workflow (not a SendMessage target), which keeps Stop.
  await expect(workflowRow.getByTestId("task-message")).toHaveCount(0);
  await expect(workflowRow.getByRole("button", { name: "Stop this task" })).toBeVisible();

  await message.click();
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toHaveValue(`Use SendMessage to send agent ${AGENT_TASK_ID} this message: `);

  await message.hover();
  await page.waitForTimeout(300);
  await page.screenshot({ path: resolve(SHOTS_DIR, "message-running-agent.png"), fullPage: false });
});
