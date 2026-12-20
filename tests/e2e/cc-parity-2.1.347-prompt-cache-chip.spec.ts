/**
 * Claude Code 2.1.347 parity — "[VSCode] Added to the new look … the minutes
 * left on the prompt cache".
 *
 * Nothing crosses the wire for this, so Claudius derives it client-side: when
 * the last real (non-`<synthetic>`) main-thread API call read from or wrote to
 * the cache, plus the main conversation's cache TTL. The TTL is the 5m/1h
 * bucket the last main-thread cache write reported in `usage.cache_creation`
 * (mixed buckets → 5m), or — before any write has been seen — the explicit
 * user-scope `promptCacheTtl` setting. With neither, nothing is shown (a wrong
 * countdown is worse than none). The StatusLine renders `cache Nm` only while
 * idle.
 *
 * The SSE stream is mocked (same harness as the 2.1.246 turn-duration spec).
 * `/api/settings` is passed through with `promptCacheTtl` stripped (or forced,
 * where a test says so) so the developer's own setting can't decide the
 * outcome.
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

async function mockChatBackend(
  page: Page,
  events: SdkEvent[],
  promptCacheTtlSetting?: "5m" | "1h",
): Promise<void> {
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

  // Pass the real settings through, minus `promptCacheTtl` (= automatic), or
  // with it forced to `promptCacheTtlSetting`.
  await page.route(
    (url) => url.pathname === "/api/settings",
    async (route: Route) => {
      if (route.request().method() !== "GET") return route.fallback();
      // The page can finish (and the context close) while this passthrough is
      // still in flight — a late settings refetch at teardown. That's harmless;
      // don't let the rejected fetch/fulfill surface as a test failure.
      try {
        const res = await route.fetch();
        const json = (await res.json().catch(() => null)) as { settings?: Record<string, unknown> } | null;
        if (json?.settings) {
          if (promptCacheTtlSetting) json.settings.promptCacheTtl = promptCacheTtlSetting;
          else delete json.settings.promptCacheTtl;
        }
        await route.fulfill({ response: res, json });
      } catch {
        /* page/context closed mid-flight */
      }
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

/**
 * A main-thread assistant reply; `cacheCreation` sets the 5m/1h write buckets,
 * `cacheRead` the tokens served from cache, `model` the reported model
 * (`"<synthetic>"` for a turn that never reached the API).
 */
function assistantEvent(
  uuid: string,
  text: string,
  at: number,
  cacheCreation?: { ephemeral_5m_input_tokens: number; ephemeral_1h_input_tokens: number },
  opts: { cacheRead?: number; model?: string } = {},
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
        model: opts.model ?? "claude-sonnet-4-6",
        content: [{ type: "text", text }],
        usage: {
          input_tokens: opts.model === "<synthetic>" ? 0 : 12,
          output_tokens: opts.model === "<synthetic>" ? 0 : 48,
          cache_read_input_tokens: opts.cacheRead ?? 0,
          cache_creation_input_tokens: written,
          ...(cacheCreation ? { cache_creation: cacheCreation } : {}),
        },
      },
    },
  };
}

test.describe("Prompt-cache minutes-left chip (CC 2.1.347)", () => {
  // Drain in-flight route callbacks before the context closes so a late
  // `/api/settings` passthrough can't fail teardown.
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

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
        // A warm prefix read back too, so the rail's CACHE tile agrees with
        // the chip in the screenshot.
        { cacheRead: 12_288 },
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
    await expect(chip).toHaveAttribute(
      "title",
      "Prompt cache expires in about 60 min — after that, the next message rebuilds the cache (slower, billed as a cache write)",
    );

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

  test("a <synthetic> reply doesn't restart the countdown", async ({ page }) => {
    await activateClaudiusWorkspace(page);
    const now = Date.now();
    // A real 1h write 40 min ago, then a turn that never reached the API
    // (the CLI's `<synthetic>` error reply) 5s ago: ~20 min left, not 60.
    await mockChatBackend(page, [
      ...PRELUDE,
      userEvent("u-1", "first question", now - 41 * 60_000),
      assistantEvent("a-1", "First answer.", now - 40 * 60_000, {
        ephemeral_5m_input_tokens: 0,
        ephemeral_1h_input_tokens: 4_096,
      }),
      userEvent("u-2", "second question", now - 10_000),
      assistantEvent("a-2", "API Error: Connection error.", now - 5_000, undefined, { model: "<synthetic>" }),
      { type: "replay_done", hasMoreAbove: false },
      { type: "turn_status", status: "idle" },
    ]);
    await page.goto("/");
    await expect(page.getByTestId("status-line-text")).toHaveText("Idle", { timeout: 15_000 });
    await expect(page.getByText("API Error: Connection error.")).toBeVisible();
    await expect(page.getByTestId("status-line-prompt-cache")).toHaveText("cache 20m");
  });

  test("the observed bucket beats the user-scope setting", async ({ page }) => {
    await activateClaudiusWorkspace(page);
    const now = Date.now();
    // User scope says 1h, but the engine (project setting / env override)
    // actually wrote to the 5m bucket — the chip follows the write.
    await mockChatBackend(
      page,
      [
        ...PRELUDE,
        userEvent("u-1", "hello", now - 10_000),
        assistantEvent("a-1", "Hi.", now - 5_000, {
          ephemeral_5m_input_tokens: 2_048,
          ephemeral_1h_input_tokens: 0,
        }),
        { type: "replay_done", hasMoreAbove: false },
        { type: "turn_status", status: "idle" },
      ],
      "1h",
    );
    await page.goto("/");
    await expect(page.getByTestId("status-line-text")).toHaveText("Idle", { timeout: 15_000 });
    await expect(page.getByText("Hi.", { exact: true })).toBeVisible();
    await expect(page.getByTestId("status-line-prompt-cache")).toHaveText("cache 5m");
  });
});
