/**
 * Claude Code 2.1.347 parity — "[VSCode] Added to the new look … the minutes
 * left on the prompt cache".
 *
 * Nothing crosses the wire for this, so Claudius derives it client-side: the
 * newest message the model saw (`lastActivityAt`) plus the main conversation's
 * cache TTL. The TTL is the explicit `promptCacheTtl` setting, or — on auto —
 * the 5m/1h bucket the last main-thread cache write reported in
 * `usage.cache_creation`. With neither, nothing is shown (a wrong countdown
 * is worse than none). The StatusLine renders `cache Nm` only while idle.
 *
 * The SSE stream is mocked (same harness as the 2.1.246 turn-duration spec).
 * `/api/settings` is passed through with `promptCacheTtl` stripped so the
 * developer's own setting can't decide the outcome — the chip here comes
 * from the observed usage bucket alone.
 *
 * Screenshot target: docs/cc-parity/2.1.347/prompt-cache-chip.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.347");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "34734734-7347-4347-8347-347347347347";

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

  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) =>
    route.fulfill({
      status: 200,
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      },
      body: sseBody(events),
    }),
  );

  await page.route("**/api/sessions/open-tabs*", async (route: Route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ activeId: null, tabs: [] }),
    }),
  );

  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, async (route: Route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ asks: [], permissions: [] }),
    }),
  );

  await page.route("**/api/limits*", async (route: Route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ limits: { sessionUsd: 0, projectDailyUsd: 0 } }),
    }),
  );

  // Pass the real settings through, minus `promptCacheTtl` (= automatic).
  await page.route(
    (url) => url.pathname === "/api/settings",
    async (route: Route) => {
      if (route.request().method() !== "GET") return route.fallback();
      const res = await route.fetch();
      const json = (await res.json().catch(() => null)) as { settings?: Record<string, unknown> } | null;
      if (json?.settings) delete json.settings.promptCacheTtl;
      return route.fulfill({ response: res, json });
    },
  );
}

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  {
    type: "sdk",
    message: { type: "system", subtype: "init", uuid: "sys-1", model: "claude-sonnet-4-6" },
  },
];

function userEvent(uuid: string, text: string, at: number): SdkEvent {
  return {
    type: "sdk",
    at,
    message: { type: "user", uuid, message: { role: "user", content: [{ type: "text", text }] } },
  };
}

/** A main-thread assistant reply; `cacheCreation` sets the 5m/1h write buckets. */
function assistantEvent(
  uuid: string,
  text: string,
  at: number,
  cacheCreation?: { ephemeral_5m_input_tokens: number; ephemeral_1h_input_tokens: number },
): SdkEvent {
  const written = cacheCreation
    ? cacheCreation.ephemeral_5m_input_tokens + cacheCreation.ephemeral_1h_input_tokens
    : 0;
  return {
    type: "sdk",
    at,
    message: {
      type: "assistant",
      uuid,
      parent_tool_use_id: null,
      message: {
        id: `msg_${uuid}`,
        model: "claude-sonnet-4-6",
        content: [{ type: "text", text }],
        usage: {
          input_tokens: 12,
          output_tokens: 48,
          cache_read_input_tokens: 0,
          cache_creation_input_tokens: written,
          ...(cacheCreation ? { cache_creation: cacheCreation } : {}),
        },
      },
    },
  };
}

test.describe("Prompt-cache minutes-left chip (CC 2.1.347)", () => {
  // The chip collapses below the @3xl/statusline breakpoint like `done`;
  // a wide viewport keeps it on screen.
  test.use({ viewport: { width: 1600, height: 900 } });

  test("idle session after a 1h cache write shows 'cache Nm'", async ({ page }) => {
    await activateClaudiusWorkspace(page);
    const now = Date.now();
    await mockChatBackend(page, [
      ...PRELUDE,
      userEvent("u-1", "Summarize the scheduler module in two sentences.", now - 20_000),
      assistantEvent(
        "a-1",
        "The scheduler stores cron jobs in SQLite and wakes once a minute to fire any that are due. Each run is recorded so missed runs can be reported after a restart.",
        now - 5_000,
        { ephemeral_5m_input_tokens: 0, ephemeral_1h_input_tokens: 18_432 },
      ),
      { type: "replay_done", hasMoreAbove: false },
      { type: "turn_status", status: "idle" },
    ]);

    await page.goto("/");

    const statusText = page.getByTestId("status-line-text");
    await expect(statusText).toBeVisible({ timeout: 15_000 });
    await expect(statusText).toHaveText("Idle");
    await expect(page.getByText("The scheduler stores cron jobs")).toBeVisible();

    const chip = page.getByTestId("status-line-prompt-cache");
    await expect(chip).toBeVisible();
    await expect(chip).toHaveText(/^cache \d+m$/);
    // 1h bucket, last activity ~5s ago → 60 minutes left (rounded up).
    await expect(chip).toHaveText("cache 60m");
    await expect(chip).toHaveAttribute("title", /Prompt cache expires in about 60 min/);

    await page.screenshot({ path: resolve(SHOTS_DIR, "prompt-cache-chip.png"), fullPage: false });
  });

  test("no chip while a turn is running, or when the TTL is unknown", async ({ page }) => {
    await activateClaudiusWorkspace(page);
    const now = Date.now();
    // Running: even with a known 5m write, the chip stays hidden mid-turn.
    await mockChatBackend(page, [
      ...PRELUDE,
      userEvent("u-1", "hello", now - 10_000),
      assistantEvent("a-1", "Working on it.", now - 2_000, {
        ephemeral_5m_input_tokens: 900,
        ephemeral_1h_input_tokens: 0,
      }),
      { type: "replay_done", hasMoreAbove: false },
      { type: "turn_status", status: "running" },
    ]);
    await page.goto("/");
    await expect(page.getByTestId("status-line-text")).toHaveText("Working", { timeout: 15_000 });
    await expect(page.getByText("Working on it.")).toBeVisible();
    await expect(page.getByTestId("status-line-prompt-cache")).toHaveCount(0);

    // Unknown TTL: auto setting and a reply with no cache-creation buckets.
    await page.unrouteAll({ behavior: "ignoreErrors" });
    await mockChatBackend(page, [
      ...PRELUDE,
      userEvent("u-2", "hello again", now - 10_000),
      assistantEvent("a-2", "Hi there.", now - 2_000),
      { type: "replay_done", hasMoreAbove: false },
      { type: "turn_status", status: "idle" },
    ]);
    await page.goto("/");
    await expect(page.getByTestId("status-line-text")).toHaveText("Idle", { timeout: 15_000 });
    await expect(page.getByText("Hi there.")).toBeVisible();
    await expect(page.getByTestId("status-line-prompt-cache")).toHaveCount(0);
  });
});
