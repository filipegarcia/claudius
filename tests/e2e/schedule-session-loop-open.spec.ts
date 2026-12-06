/**
 * Schedule page — a Session loops card opens the session that owns the loop.
 *
 * The card's "in <session title>" line is a link stretched over the whole
 * card (`after:inset-0`), so a click anywhere on the card goes to
 * `/?session=<id>`. The cancel ✕ sits above the link (`relative z-10`) and
 * must still cancel without navigating.
 */

import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const NOW = Date.now();
const SESSION_ID = "e2e-loop-owner-session";

const LOOP = {
  kind: "cron",
  id: "e2e-loop-1",
  toolUseId: "toolu_e2e_loop_1",
  cron: "*/10 * * * *",
  humanSchedule: "Every 10 minutes",
  delaySeconds: null,
  prompt: "Rust-port merge loop over rust/TODO.md",
  recurring: true,
  durable: false,
  startedAt: NOW - 60_000,
  cancelled: false,
  sessionId: SESSION_ID,
  sessionTitle: "Rust todo file",
};

async function mockSchedule(page: Page): Promise<{ cancels: unknown[] }> {
  const cancels: unknown[] = [];
  await page.route("**/api/schedule", (route: Route) =>
    route.request().method() === "GET" ? route.fulfill({ json: { jobs: [] } }) : route.fallback(),
  );
  await page.route("**/api/schedule/session-loops*", (route: Route) => route.fulfill({ json: { loops: [LOOP] } }));
  await page.route("**/api/schedule/session-loops/cancel", (route: Route) => {
    cancels.push(route.request().postDataJSON());
    return route.fulfill({ json: { ok: true } });
  });
  return { cancels };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("clicking a session loop card opens its session", async ({ page }) => {
  await mockSchedule(page);
  await page.goto("/schedule");

  const card = page.getByTestId("schedule-session-loop");
  await expect(card).toBeVisible({ timeout: 15_000 });
  await expect(card.getByTestId("schedule-session-loop-open")).toHaveAttribute(
    "href",
    `/?session=${SESSION_ID}`,
  );

  // Click the prompt area, not the link text: the stretched link must cover it.
  await card.click({ position: { x: 40, y: 30 } });
  await page.waitForURL(new RegExp(`[?&]session=${SESSION_ID}`), { timeout: 15_000 });
});

test("the cancel button on a loop card cancels without opening the session", async ({ page }) => {
  const { cancels } = await mockSchedule(page);
  await page.goto("/schedule");

  const card = page.getByTestId("schedule-session-loop");
  await expect(card).toBeVisible({ timeout: 15_000 });
  await card.getByTestId("scheduled-loop-cancel").click();

  await expect.poll(() => cancels.length).toBe(1);
  expect(cancels[0]).toEqual({ sessionId: SESSION_ID, loopId: LOOP.id });
  await expect(page).toHaveURL(/\/schedule$/);
});
