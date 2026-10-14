/**
 * SDK 0.3.299 — `CronCreate` / `CronList` tool outputs gained an optional
 * `nextFireAt` (epoch ms of the job's next run). Claudius reads it from the
 * structured `tool_use_result` and shows a "next in <countdown>" chip on the
 * Activity-rail loop chip; a later `CronList` refreshes it.
 *
 * Mocks the chat backend with a routed SSE fixture (same shape as
 * `cc-parity-2.1.295-stop-self-paced-loop`).
 *
 * Screenshot target: docs/sdk-updates/0.3.299/cron-next-fire-at.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/sdk-updates/0.3.299");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000003299nf1";
const NOW = Date.now();

type SdkEvent = Record<string, unknown>;

function sseBody(events: SdkEvent[]): string {
  // The mocked body ends immediately, so the browser's automatic EventSource
  // reconnect (~3s) re-requests the fixture — that's how events pushed
  // mid-test get delivered.
  return events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("");
}

async function mockChatBackend(
  page: Page,
  events: SdkEvent[],
): Promise<{ inputs: Array<{ text?: string }> }> {
  const inputs: Array<{ text?: string }> = [];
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
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/input`, async (route: Route) => {
    inputs.push(route.request().postDataJSON());
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ ok: true }),
    });
  });
  await page.route("**/api/sessions/open-tabs", async (route: Route) => {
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
  return { inputs };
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


const CREATE_NEXT = NOW + 10 * 60_000;
const LIST_NEXT = NOW + 25 * 60_000;

const cronCreateUse: SdkEvent = {
  type: "sdk",
  at: NOW,
  message: {
    type: "assistant",
    uuid: "a-cron-1",
    parent_tool_use_id: null,
    message: {
      id: "msg_cron_1",
      model: "claude-sonnet-4-6",
      content: [
        {
          type: "tool_use",
          id: "toolu_cron_1",
          name: "CronCreate",
          input: { cron: "*/10 * * * *", prompt: "check the deploy dashboard", recurring: true },
        },
      ],
      usage: { input_tokens: 40, output_tokens: 20 },
    },
  },
};

const cronCreateResult: SdkEvent = {
  type: "sdk",
  at: NOW + 100,
  message: {
    type: "user",
    uuid: "u-cron-1",
    parent_tool_use_id: null,
    message: {
      role: "user",
      content: [
        {
          type: "tool_result",
          tool_use_id: "toolu_cron_1",
          content:
            "Scheduled recurring job 1545ddb6 (Every 10 minutes). Session-only (not written to disk, dies when Claude exits).",
        },
      ],
    },
    tool_use_result: {
      id: "1545ddb6",
      humanSchedule: "Every 10 minutes",
      recurring: true,
      durable: false,
      nextFireAt: CREATE_NEXT,
    },
  },
};

const cronListUse: SdkEvent = {
  type: "sdk",
  at: NOW + 200,
  message: {
    type: "assistant",
    uuid: "a-cron-2",
    parent_tool_use_id: null,
    message: {
      id: "msg_cron_2",
      model: "claude-sonnet-4-6",
      content: [{ type: "tool_use", id: "toolu_cron_2", name: "CronList", input: {} }],
      usage: { input_tokens: 40, output_tokens: 20 },
    },
  },
};

const cronListResult: SdkEvent = {
  type: "sdk",
  at: NOW + 300,
  message: {
    type: "user",
    uuid: "u-cron-2",
    parent_tool_use_id: null,
    message: {
      role: "user",
      content: [
        {
          type: "tool_result",
          tool_use_id: "toolu_cron_2",
          content: "1545ddb6 — Every 10 minutes: check the deploy dashboard",
        },
      ],
    },
    tool_use_result: {
      jobs: [
        {
          id: "1545ddb6",
          cron: "*/10 * * * *",
          humanSchedule: "Every 10 minutes",
          prompt: "check the deploy dashboard",
          recurring: true,
          durable: false,
          nextFireAt: LIST_NEXT,
        },
      ],
    },
  },
};

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("SDK 0.3.299 — CronCreate / CronList nextFireAt", () => {
  test("the loop chip shows when the cron fires next, and CronList refreshes it", async ({ page }) => {
    const events: SdkEvent[] = [...PRELUDE, cronCreateUse, cronCreateResult];
    await mockChatBackend(page, events);
    await page.goto("/");

    const rail = page.getByTestId("activity-section-loops");
    await expect(rail).toBeVisible({ timeout: 15_000 });
    await expect(rail).toContainText("Every 10 minutes");
    const chip = rail.getByTestId("loop-next-fire");
    await expect(chip).toHaveText(/next in (9|10)m/);

    // A CronList result carries a fresher nextFireAt; it arrives on the
    // EventSource's next reconnect of the mocked stream.
    events.push(cronListUse, cronListResult);
    await expect(chip).toHaveText(/next in (24|25)m/, { timeout: 20_000 });
    await expect(rail.locator("li")).toHaveCount(1);

    await chip.scrollIntoViewIfNeeded();
    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "cron-next-fire-at.png"), fullPage: false });
  });
});
