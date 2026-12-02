/**
 * CC 2.1.334 parity — "Fixed scheduled tasks with a cron step over 59 minutes
 * or 23 hours being listed with an interval they do not run at."
 *
 * `*\/90 * * * *` only matches minute 0 (the minute field is 0-59), so it
 * fires once an hour. `describeCron` used to echo the raw step and call it
 * "Every 90 minutes". It now normalizes over-range steps (unit-tested in
 * `tests/unit/cc-parity-2.1.334-cron-step-describe.test.ts`). This spec checks
 * both places the Schedule page shows the description: the job detail's
 * "Schedule" stat and the cron editor hint in the new-job form.
 *
 * Screenshot target: docs/cc-parity/2.1.334/cron-step.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const NOW = Date.now();
const JOB_ID = "e2e-job-2-1-334-cron-step";

async function mockSchedule(page: Page): Promise<void> {
  const jobs = [
    {
      id: JOB_ID,
      name: "Deploy queue sweep",
      cron: "*/90 * * * *",
      prompt: "Check the deploy queue and summarize anything stuck.",
      cwd: "/home/dev/claudius",
      enabled: true,
      createdAt: NOW - 86_400_000,
      updatedAt: NOW - 86_400_000,
      lastRunAt: NOW - 20 * 60_000,
      nextRunAt: NOW + 40 * 60_000,
    },
  ];
  await page.route("**/api/schedule", async (route: Route) => {
    if (route.request().method() === "GET") return route.fulfill({ json: { jobs } });
    return route.fallback();
  });
  await page.route(`**/api/schedule/${JOB_ID}/runs*`, (route: Route) => route.fulfill({ json: { runs: [] } }));
  await page.route("**/api/schedule/session-loops*", (route: Route) => route.fulfill({ json: { loops: [] } }));
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockSchedule(page);
});

test("a */90 job is listed as running every hour, not every 90 minutes", async ({ page }) => {
  await page.goto("/schedule");

  await page.getByRole("button", { name: /Deploy queue sweep/ }).click();
  const scheduleStat = page.locator("div:has(> span:text-is('Schedule'))");
  await expect(scheduleStat).toBeVisible({ timeout: 15_000 });
  await expect(scheduleStat).toContainText("Every hour");
  await expect(scheduleStat).not.toContainText("90 minutes");
  // The raw expression is still shown beside it.
  await expect(page.locator("div:has(> span:text-is('Cron'))")).toContainText("*/90 * * * *");

  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "cron-step.png"), fullPage: false });
});

test("the cron editor describes a */90 step as every hour", async ({ page }) => {
  await page.goto("/schedule");
  await page.getByRole("button", { name: "New job" }).click();

  const cronInput = page.getByPlaceholder("*/5 * * * *");
  await expect(cronInput).toBeVisible({ timeout: 15_000 });
  await cronInput.fill("*/90 * * * *");

  const form = page.locator("form");
  await expect(form.getByText("Every hour", { exact: true })).toBeVisible();
  await expect(form).not.toContainText("90 minutes");

  // Over-range hour steps collapse the same way: */30 in the hour field only hits hour 0.
  await cronInput.fill("0 */30 * * *");
  await expect(form.getByText("At 12:00 AM", { exact: true })).toBeVisible();
  await expect(form).not.toContainText("30 hours");
});
