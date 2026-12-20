/**
 * SDK 0.3.348 — `SDKAPIRetryMessage.usage_limit`.
 *
 * Present only while an unattended retry (CLAUDE_CODE_RETRY_WATCHDOG) waits
 * for the account's usage limit to reset. `describeApiRetry`
 * (lib/client/api-retry.ts) renders a dedicated "Waiting for your … to reset"
 * line in the spinner tip, wired through use-session.ts.
 *
 * Screenshot: docs/sdk-updates/0.3.348/api-retry-usage-limit.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/sdk-updates/0.3.348");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000000030348";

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
  { type: "turn_status", status: "running" },
  {
    type: "sdk",
    message: {
      type: "assistant",
      uuid: "a1",
      parent_tool_use_id: null,
      message: {
        model: "claude-sonnet-4-6",
        content: [{ type: "text", text: "Let me check that for you…" }],
        usage: { input_tokens: 50, output_tokens: 8 },
      },
    },
  },
];

function apiRetryUsageLimitEvent(resetsAt: number): SdkEvent {
  return {
    type: "sdk",
    message: {
      type: "system",
      subtype: "api_retry",
      uuid: "retry-usage-limit-1",
      session_id: FAKE_SESSION_ID,
      attempt: 1,
      max_retries: 10,
      retry_delay_ms: 600_000,
      error_status: 429,
      error: "rate_limit",
      usage_limit: { rate_limit_type: "five_hour", resets_at: resetsAt },
    },
  };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("SDK 0.3.348 — api_retry usage_limit", () => {
  test("a usage_limit retry shows the limit name and reset wait in the spinner tip", async ({ page }) => {
    const resetsAt = Math.floor(Date.now() / 1000) + 2 * 3600 + 30 * 60;
    await mockChatBackend(page, [...PRELUDE, apiRetryUsageLimitEvent(resetsAt)]);
    await page.goto("/");

    await expect(page.getByText("Claude is working…")).toBeVisible({ timeout: 15_000 });

    const tip = page.getByTestId("spinner-tip");
    await expect(tip).toBeVisible({ timeout: 15_000 });
    await expect(tip).toContainText("Waiting for your 5-hour usage limit to reset");
    await expect(tip).toContainText("Claude will retry automatically");
    await expect(tip).not.toContainText("Retrying the request");
    await expect(page.getByTestId("spinner-tip-status-link")).toHaveCount(0);

    await tip.scrollIntoViewIfNeeded();
    await page.waitForTimeout(200);
    await page.screenshot({
      path: resolve(SHOTS_DIR, "api-retry-usage-limit.png"),
      fullPage: false,
    });
  });
});
