/**
 * CC 2.1.347 — "[Claude Code on the web] Fixed scheduled tasks showing a run
 * as completed when it had ended with a question from Claude".
 *
 * Claudius's scheduled jobs run with no one to answer an AskUserQuestion, so
 * a run that ends on one is recorded as `needs_input` instead of `success`,
 * with a past-tense note carrying the question. The Schedule page shows it as
 * a blue "Needs input" pill (apart from amber `cancelled`), never the raw
 * code, and a completed run keeps its own pill.
 *
 * The fixture mirrors what the server records: an AskUserQuestion tool_use,
 * the SDK's denial tool_result, Claude's text question, then the result whose
 * `permission_denials` lists the question.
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

const QUESTION = "Should the notes cover only `main`, or the release branches too?";
const NOTE = `Claude stopped on a question nobody was there to answer: ${QUESTION}`;
const ASK_INPUT = {
  questions: [
    {
      question: QUESTION,
      header: "Scope",
      options: [{ label: "Only main" }, { label: "Release branches too" }],
      multiSelect: false,
    },
  ],
};

const RUNS = [
  {
    id: "run-question",
    jobId: JOB.id,
    startedAt: NOW - 600_000,
    endedAt: NOW - 600_000 + 18_400,
    status: "needs_input",
    note: NOTE,
    costUsd: 0.0312,
    transcript: [
      {
        type: "sdk",
        message: {
          type: "assistant",
          parent_tool_use_id: null,
          message: {
            id: "msg_ask",
            role: "assistant",
            content: [{ type: "tool_use", id: "toolu_ask", name: "AskUserQuestion", input: ASK_INPUT }],
          },
        },
      },
      {
        type: "sdk",
        message: {
          type: "user",
          parent_tool_use_id: null,
          message: {
            role: "user",
            content: [
              {
                type: "tool_result",
                tool_use_id: "toolu_ask",
                is_error: true,
                content: "This session has no way to ask the user; the question was not shown.",
              },
            ],
          },
        },
      },
      {
        type: "sdk",
        message: {
          type: "assistant",
          parent_tool_use_id: null,
          message: { id: "msg_text", role: "assistant", content: [{ type: "text", text: QUESTION }] },
        },
      },
      {
        type: "sdk",
        message: {
          type: "result",
          subtype: "success",
          is_error: true,
          result: QUESTION,
          total_cost_usd: 0.0312,
          permission_denials: [
            { tool_name: "AskUserQuestion", tool_use_id: "toolu_ask", tool_input: ASK_INPUT, auto_mode_unchecked: "nobody_to_ask" },
          ],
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
  // Blue: not the emerald "success" tone, nor amber "cancelled", nor sky "running".
  await expect(askPill).toHaveClass(/blue/);
  await expect(askPill).not.toHaveClass(/emerald|amber|sky/);
  // The row's note is past tense, promises nothing, and shows what was asked.
  await expect(page.getByText(`· ${NOTE}`, { exact: false })).toBeVisible();
  await expect(page.getByText(/waiting for an answer|needs your input/i)).toHaveCount(0);

  // A completed run keeps its own pill.
  const okPill = page.getByTestId("run-status-run-ok");
  await expect(okPill).toHaveText("success");
  await expect(okPill).toHaveClass(/emerald/);

  // Neither the raw status nor the raw note code leaks into the page.
  await page.getByTestId("run-status-run-question").click();
  await expect(page.getByText("Status", { exact: true }).locator("xpath=following-sibling::span[1]")).toHaveText(
    "Needs input",
  );
  await expect(page.locator("pre").filter({ hasText: '"name":"AskUserQuestion"' })).toBeVisible();
  await expect(page.getByText("needs_input")).toHaveCount(0);
  await expect(page.getByText("ended_with_question")).toHaveCount(0);

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "schedule-needs-input.png"), fullPage: false });
});
