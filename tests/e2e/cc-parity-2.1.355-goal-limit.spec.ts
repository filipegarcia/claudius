/**
 * CC 2.1.354 parity — "Improved /goal: … it says when only a limit such as
 * 'or stop after 20 turns' ended the goal".
 *
 * Claudius's goal could only end as "Goal achieved", so a goal whose
 * user-written stop condition ran out without success was celebrated. The
 * `report_goal_achieved` tool now takes `outcome: "limit_reached"`, carried
 * to the client as `goal_changed { endedBy: "limit" }`, and the banner shows
 * a neutral "Goal ended — limit reached" strip with the agent's summary.
 *
 * Driven from a canned SSE stream (the event the server broadcasts from
 * `Session.markGoalAchieved`), in the full chat chrome.
 *
 * Screenshot target: docs/cc-parity/2.1.355/goal-limit-reached.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.355");
mkdirSync(SHOTS_DIR, { recursive: true });

const SID = "aaaaaaaa-bbbb-cccc-dddd-00000354g101";
const GOAL = "Get the checkout e2e suite green, or stop after 20 turns";
const SUMMARY = "Stopped at the 20-turn limit: 11 of 13 checkout specs pass; the 2 payment-retry specs still time out.";

async function setup(page: Page, endedBy: "limit" | "achieved"): Promise<void> {
  await mockChatBackend(page, SID, [
    { type: "ready", sessionId: SID },
    initEvent("sys-init-354gl"),
    userText("u-354gl-1", GOAL),
    assistantText(
      "a-354gl-1",
      "I've hit the 20-turn limit you set. 11 of 13 checkout specs now pass; the two payment-retry specs still time out waiting on the mocked gateway.",
    ),
    {
      type: "goal_changed",
      goal: GOAL,
      achieved: true,
      summary: SUMMARY,
      setAt: Date.now() - 60_000,
      achievedAt: Date.now(),
      endedBy,
    },
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.route(`**/api/sessions/${SID}/prompt-draft`, (route: Route) =>
    route.request().method() === "GET"
      ? route.fulfill({ json: { text: "", images: [] } })
      : route.fulfill({ json: { ok: true } }),
  );
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a goal ended only by its limit shows a neutral 'limit reached' strip", async ({ page }) => {
  await setup(page, "limit");
  await page.goto("/");

  const banner = page.getByTestId("goal-banner");
  await expect(banner).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("goal-banner-text")).toHaveText(GOAL);
  await expect(banner).toHaveAttribute("data-ended-by", "limit");
  await expect(banner).toHaveAttribute("data-achieved", "0");
  await expect(page.getByTestId("goal-banner-limit")).toHaveText("Goal ended — limit reached");
  await expect(page.getByTestId("goal-banner-summary")).toHaveText(SUMMARY);
  await expect(banner).not.toContainText("Goal achieved");
  // The transcript the goal ran over is on screen too.
  await expect(page.getByText("I've hit the 20-turn limit you set.")).toBeVisible();

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "goal-limit-reached.png"), fullPage: false });
});

test("a goal that was achieved still celebrates", async ({ page }) => {
  await setup(page, "achieved");
  await page.goto("/");

  const banner = page.getByTestId("goal-banner");
  await expect(banner).toHaveAttribute("data-achieved", "1", { timeout: 15_000 });
  await expect(banner).toContainText("Goal achieved");
  await expect(page.getByTestId("goal-banner-limit")).toHaveCount(0);
});
