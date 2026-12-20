/**
 * SDK 0.3.335 — two user-visible changes:
 *
 *  1. `Interrupt` hook event (new in the SDK's `HOOK_EVENTS`). Mirrored in
 *     `lib/shared/hook-events.ts`, so the `/hooks` editor lists it under
 *     "Session lifecycle".
 *  2. `utilization_precise` on `get_usage`'s rate-limit windows and
 *     `model_scoped` rows. `/cost` prints the one-decimal figure when the
 *     server sends it, and falls back to the whole number when it doesn't.
 *
 * Screenshot targets: docs/sdk-updates/0.3.335/interrupt-hook.png,
 *                     docs/sdk-updates/0.3.335/precise-usage-cost.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/sdk-updates/0.3.335");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000003335a01";

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("/hooks lists the Interrupt event under Session lifecycle", async ({ page }) => {
  await page.goto("/hooks");
  await page.getByLabel("Search hooks").fill("Interrupt");

  const row = page.getByText("Interrupt", { exact: true });
  await expect(row).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Session lifecycle", { exact: true })).toBeVisible();
  await expect(page.getByText(/interrupt ends the main conversation's turn/i)).toBeVisible();

  // Output is ignored, so it must not advertise "can block".
  const item = page.locator("li", { has: row });
  await expect(item.getByText("can block")).toHaveCount(0);

  await row.scrollIntoViewIfNeeded();
  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "interrupt-hook.png"), fullPage: false });
});

test("/cost shows one-decimal utilization_precise, falling back to whole numbers", async ({ page }) => {
  const resets = new Date(Date.now() + 3600_000).toISOString();
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-init-335a"),
    { type: "replay_done", hasMoreAbove: false },
    {
      type: "plan_usage",
      subscriptionType: "max",
      rateLimitsAvailable: true,
      rateLimits: {
        fiveHour: { utilization: 43, utilizationPrecise: 42.7, resetsAt: resets },
        sevenDay: { utilization: 18, resetsAt: resets },
      },
      modelScoped: [{ displayName: "Fable", utilization: 9, utilizationPrecise: 8.6, resetsAt: resets }],
    },
  ]);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("/cost");
  await page.getByTestId("prompt-send").click();

  const section = page.getByTestId("plan-usage-section");
  await expect(section).toBeVisible({ timeout: 5_000 });
  await expect(section).toContainText("42.7%");
  await expect(section).toContainText("18%");
  await expect(section).not.toContainText("18.0%");
  await expect(page.getByTestId("model-scoped-window")).toContainText("8.6%");

  await section.scrollIntoViewIfNeeded();
  await page.waitForTimeout(300);
  await page.screenshot({ path: resolve(SHOTS_DIR, "precise-usage-cost.png"), fullPage: false });
});
