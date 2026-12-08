/**
 * SDK 0.3.337 — the terminal `task_notification` gained
 * `reason: "unfinished_at_resume"` (and `task_type`): a resumed process found,
 * in the transcript, a task with no record of its end and closed it. Without
 * surfacing this, such a task reads like an ordinary stop/failure in the rail.
 * This spec asserts the "Recent" row reads "failed (unfinished)" with an
 * explanatory tooltip, and that an ordinary failure stays plain.
 *
 * Screenshot target:
 * docs/sdk-updates/0.3.337/task-notification-unfinished-at-resume.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SCREENSHOT_DIR = resolve(process.cwd(), "docs/sdk-updates/0.3.337");
mkdirSync(SCREENSHOT_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000000337u1";
const TASK_TOOL_USE_ID = "toolu_workflow_report";
const NOW = Date.now();

type SdkEvent = Record<string, unknown>;

function sseBody(events: SdkEvent[]): string {
  return events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("");
}

async function mockChatBackend(page: Page, events: SdkEvent[]): Promise<void> {
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ id: FAKE_SESSION_ID }),
    });
  });

  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) => {
    return route.fulfill({
      status: 200,
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      },
      body: sseBody(events),
    });
  });

  await page.route("**/api/sessions/open-tabs*", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ activeId: null, tabs: [] }),
    });
  });

  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ asks: [], permissions: [] }),
    });
  });

  await page.route("**/api/limits*", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ limits: { sessionUsd: 0, projectDailyUsd: 0 } }),
    });
  });
}

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  {
    type: "sdk",
    message: {
      type: "system",
      subtype: "init",
      uuid: "sys-init-0",
      model: "claude-sonnet-4-6",
    },
  },
  { type: "replay_done", hasMoreAbove: false },
];

/** The turn spawns a long-running backgrounded workflow subagent. */
// Uses the "Task" tool name (a plain subagent spawn), deliberately NOT
// "Workflow" — a tool_result for a "Workflow" tool_use triggers a separate
// provisional-task-seeding path in use-session.ts (see `upsertProvisionalTask`
// around line 3040), which would be a confounder here since this spec never
// sends that tool_result and wants only the task_started/task_notification
// system events (and, in the last test, task_snapshot) to drive task state.
const WORKFLOW_TOOL_USE: SdkEvent = {
  type: "sdk",
  at: NOW,
  message: {
    type: "assistant",
    uuid: "a1",
    parent_tool_use_id: null,
    message: {
      id: "msg_1",
      model: "claude-sonnet-4-6",
      content: [
        { type: "text", text: "Kicking off the nightly report workflow in the background." },
        {
          type: "tool_use",
          id: TASK_TOOL_USE_ID,
          name: "Task",
          input: { description: "nightly-report", prompt: "Generate the nightly report" },
        },
      ],
      usage: { input_tokens: 40, output_tokens: 20 },
    },
  },
};

const TASK_STARTED: SdkEvent = {
  type: "sdk",
  at: NOW + 300,
  message: {
    type: "system",
    subtype: "task_started",
    uuid: "sys-task-started",
    task_id: "task_nightly_report",
    tool_use_id: TASK_TOOL_USE_ID,
    description: "Generate the nightly report",
    task_type: "local_workflow",
    is_backgrounded: true,
  },
};

/** Closed on resume — no task_started was sent by this process. */
const TASK_NOTIFICATION_UNFINISHED: SdkEvent = {
  type: "sdk",
  at: NOW + 1500,
  message: {
    type: "system",
    subtype: "task_notification",
    uuid: "sys-task-notification",
    task_id: "task_nightly_report",
    tool_use_id: TASK_TOOL_USE_ID,
    status: "failed",
    reason: "unfinished_at_resume",
    task_type: "local_workflow",
    summary: "Closed on resume: no record of its end",
  },
};

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("Task notification unfinished_at_resume reason (SDK 0.3.337)", () => {
  test("a task closed on resume reads 'failed (unfinished)' in the Recent rail", async ({ page }) => {
    await mockChatBackend(page, [
      ...PRELUDE,
      WORKFLOW_TOOL_USE,
      TASK_STARTED,
      TASK_NOTIFICATION_UNFINISHED,
    ]);
    await page.goto("/");

    const rightRail = page.locator('[data-pane-name="right-rail"]');
    await expect(rightRail).toBeVisible({ timeout: 15_000 });

    const recent = page.locator('[data-pane-name="recent"]');
    await expect(recent).toBeVisible({ timeout: 15_000 });
    await expect(recent).toContainText("Generate the nightly report");

    const statusLabel = recent.getByTestId("task-status");
    await expect(statusLabel).toHaveText("failed (unfinished)");
    await expect(statusLabel).toHaveAttribute(
      "title",
      "Closed when the session resumed: the transcript had no record of this task ending, so it may have stopped earlier — not a user or agent action.",
    );

    await recent.scrollIntoViewIfNeeded();
    await page.waitForTimeout(300);

    await page.screenshot({
      path: resolve(SCREENSHOT_DIR, "task-notification-unfinished-at-resume.png"),
      fullPage: false,
    });
  });

  test("an ordinary failure (no reason) reads plain 'failed' with no tooltip", async ({ page }) => {
    await mockChatBackend(page, [
      ...PRELUDE,
      WORKFLOW_TOOL_USE,
      TASK_STARTED,
      {
        ...TASK_NOTIFICATION_UNFINISHED,
        message: {
          ...(TASK_NOTIFICATION_UNFINISHED.message as Record<string, unknown>),
          reason: undefined,
          task_type: undefined,
          summary: "Workflow failed",
        },
      },
    ]);
    await page.goto("/");

    const recent = page.locator('[data-pane-name="recent"]');
    await expect(recent).toBeVisible({ timeout: 15_000 });
    const statusLabel = recent.getByTestId("task-status");
    await expect(statusLabel).toHaveText("failed");
    expect(await statusLabel.getAttribute("title")).toBeNull();
  });
});
