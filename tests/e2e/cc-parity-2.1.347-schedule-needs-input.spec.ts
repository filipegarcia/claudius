/**
 * CC 2.1.347 — "[Claude Code on the web] Fixed scheduled tasks showing a run
 * as completed when it had ended with a question from Claude".
 *
 * Claudius's scheduled jobs run with no one to answer an AskUserQuestion, so
 * a run that ends on one is recorded as `needs_input` (with a readable note)
 * instead of `success`. The Schedule page shows it as an amber "Needs input"
 * pill, never the raw code, and a completed run keeps its own pill.
 *
 * The Schedule page's read endpoints are mocked (same pattern as
 * cc-parity-2.1.302-schedule-runs); the server-side recording is covered by
 * tests/unit/cc-parity-2.1.347-schedule-needs-input.test.ts.
 *
 * Screenshot target: docs/cc-parity/2.1.347/schedule-needs-input.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.347");
mkdirSync(SHOTS_DIR, { recursive: true });

const NOW = Date.now();

const JOB = {
  id: "e2e-job-2-1-347",
  name: "Weekly release notes",
  cron: "0 9 * * 1",
  prompt: "Draft release notes for this week's merged PRs.",
  cwd: process.cwd(),
  enabled: true,
  createdAt: NOW - 14 * 86_400_000,
  updatedAt: NOW - 14 * 86_400_000,
  nextRunAt: NOW + 3 * 86_400_000,
  lastRunAt: NOW - 600_000,
  lastStatus: "needs_input",
};

const RUNS = [
  {
    id: "run-question",
    jobId: JOB.id,
    startedAt: NOW - 600_000,
    endedAt: NOW - 600_000 + 18_400,
    status: "needs_input",
    note: "ended_with_question",
    costUsd: 0.0312,
    transcript: [
      {
        type: "sdk",
        message: {
          type: "assistant",
          parent_tool_use_id: null,
          message: {
            role: "assistant",
            content: [{ type: "text", text: "Should the notes cover only `main`, or the release branches too?" }],
          },
        },
      },
    ],
  },
  {
    id: "run-ok",
    jobId: JOB.id,
    startedAt: NOW - 7 * 86_400_000,
    endedAt: NOW - 7 * 86_400_000 + 22_000,
    status: "success",
    costUsd: 0.0287,
  },
];

async function mockSchedule(page: Page): Promise<void> {
  await page.route("**/api/schedule", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ jobs: [JOB] }) });
  });
  await page.route(`**/api/schedule/${JOB.id}/runs*`, async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ runs: RUNS }) });
  });
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a scheduled run that ended with a question reads Needs input, not completed", async ({ page }) => {
  await mockSchedule(page);
  await page.goto("/schedule");
  await expect(page.getByRole("heading", { name: JOB.name })).toBeVisible({ timeout: 15_000 });

  const askPill = page.getByTestId("run-status-run-question");
  await expect(askPill).toBeVisible();
  await expect(askPill).toHaveText("Needs input");
  // Amber, not the emerald "success" tone.
  await expect(askPill).toHaveClass(/amber/);
  await expect(askPill).not.toHaveClass(/emerald/);
  await expect(page.getByText(/· Claude asked a question and is waiting for an answer$/)).toBeVisible();

  // A completed run keeps its own pill.
  const okPill = page.getByTestId("run-status-run-ok");
  await expect(okPill).toHaveText("success");
  await expect(okPill).toHaveClass(/emerald/);

  // Neither the raw status nor the raw note code leaks into the page.
  await page.getByTestId("run-status-run-question").click();
  await expect(page.getByText("Should the notes cover only")).toBeVisible();
  await expect(page.getByText("needs_input")).toHaveCount(0);
  await expect(page.getByText("ended_with_question")).toHaveCount(0);

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "schedule-needs-input.png"), fullPage: false });
});
