/**
 * CC 2.1.334 parity — "[VSCode] Fixed the limit-reached banner calling the
 * weekly limit 'weekly Sonnet limit' on Pro and Enterprise plans".
 *
 * On Pro and Enterprise the CLI names the `seven_day_sonnet` window just
 * "weekly limit"; Claudius's inline `RateLimitHitPanel` and the rejected
 * `RateLimitPill` labelled it "weekly Sonnet limit" on every plan. A Max
 * session keeps the Sonnet wording (control case).
 *
 * Harness copied from cc-parity-2.1.326-rate-limit-reset-and-hook-stop.spec.ts.
 *
 * Screenshot: docs/cc-parity/2.1.334/weekly-limit-label.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { apiErrorText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const PRO_SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002334w01";
const MAX_SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002334w02";

/**
 * The app-wide updater banner reflects the dev machine's real updater state
 * (not mocked here) and has nothing to do with this feature — dismiss it so
 * the screenshot shows the page chrome without unrelated noise.
 */
async function dismissUpdaterBanner(page: Page): Promise<void> {
  const dismiss = page.getByRole("button", {
    name: /^Dismiss (updater error|update-feed notice|for this session|for 24 hours|until a newer version is available)$/,
  });
  for (let i = 0; i < 3 && (await dismiss.count()) > 0; i++) {
    await dismiss.first().click().catch(() => {});
  }
}

// Still in the future, so the panel is live (countdown + next steps).
const RESETS_AT = Math.floor(Date.now() / 1000) + 3 * 24 * 3600;

function sonnetLimitTranscript(sessionId: string, plan: string): SdkEvent[] {
  return [
    { type: "ready", sessionId },
    initEvent(`sys-init-334w-${plan}`),
    userText("u-1", "Port the settings loader to the new config schema."),
    { type: "replay_done", hasMoreAbove: false },
    // Plan tier arrives before the hit so the panel captures it.
    { type: "plan_usage", subscriptionType: plan, rateLimitsAvailable: false, rateLimits: null },
    {
      type: "sdk",
      message: {
        type: "rate_limit_event",
        uuid: `rl-334-${plan}`,
        session_id: sessionId,
        rate_limit_info: { status: "rejected", rateLimitType: "seven_day_sonnet", resetsAt: RESETS_AT },
      },
    },
    apiErrorText(`a-hit-334-${plan}`, "Usage limit reached · resets Friday 9am"),
  ];
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("CC 2.1.334 — weekly limit label", () => {
  test("a Pro plan's seven_day_sonnet hit reads 'weekly limit'", async ({ page }) => {
    await mockChatBackend(page, PRO_SESSION, sonnetLimitTranscript(PRO_SESSION, "pro"));
    await page.goto("/");

    const panel = page.getByTestId("rate-limit-hit-panel");
    await expect(panel).toBeVisible({ timeout: 15_000 });
    await expect(panel).toContainText("You've hit your weekly limit");
    await expect(panel).not.toContainText("Sonnet");
    // Live panel: countdown still shown (the 2.1.326 after-reset path is untouched).
    await expect(panel).toContainText("until reset");

    // The event-driven rejected pill uses the same label (capitalized).
    await expect(page.getByText(/You've hit your Weekly limit/)).toHaveCount(1);
    // Scoped to the limit-reached headlines: the Activity rail's usage meter
    // still names the window by its plan-usage key ("Weekly Sonnet limit"),
    // which this fix doesn't touch.
    await expect(page.getByText(/You've hit your weekly Sonnet limit/i)).toHaveCount(0);

    await dismissUpdaterBanner(page);
    await panel.scrollIntoViewIfNeeded();
    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "weekly-limit-label.png"), fullPage: false });
  });

  test("a Max plan's seven_day_sonnet hit keeps 'weekly Sonnet limit'", async ({ page }) => {
    await mockChatBackend(page, MAX_SESSION, sonnetLimitTranscript(MAX_SESSION, "max"));
    await page.goto("/");

    const panel = page.getByTestId("rate-limit-hit-panel");
    await expect(panel).toBeVisible({ timeout: 15_000 });
    await expect(panel).toContainText("You've hit your weekly Sonnet limit");
    await expect(page.getByText(/You've hit your Weekly Sonnet limit/)).toHaveCount(1);
  });
});
