/**
 * CC 2.1.334 parity — "[Claude Code on the web] Fixed the browser's Back
 * button dropping unsaved changes in the scheduled task dialog without
 * asking."
 *
 * The Schedule page's New job form already confirmed on Cancel and on the
 * header toggle, but the browser's Back button is a client-side route change
 * in the App Router, so it threw the typed job away. `useConfirmBackWhenDirty`
 * now pushes a same-URL sentinel entry while the form is dirty and asks
 * "Discard unsaved changes?" when Back pops it.
 *
 * The prompt is a native `window.confirm`, which can't be captured in a
 * screenshot, so this spec has no PNG.
 */

import { test, expect, type Page, type Route, type Dialog } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const NOW = Date.now();
const NAME_PLACEHOLDER = "Daily build status";
const PROMPT_PLACEHOLDER = "Summarize today's commits and post a 3-bullet update.";

async function mockSchedule(page: Page): Promise<void> {
  const jobs: Record<string, unknown>[] = [];
  await page.route("**/api/schedule", async (route: Route) => {
    const method = route.request().method();
    if (method === "GET") return route.fulfill({ json: { jobs } });
    if (method === "POST") {
      const body = route.request().postDataJSON() as Record<string, unknown>;
      const job = {
        id: "e2e-job-2-1-334",
        name: body.name,
        cron: body.cron,
        prompt: body.prompt,
        cwd: process.cwd(),
        enabled: true,
        createdAt: NOW,
        updatedAt: NOW,
        nextRunAt: NOW + 3_600_000,
      };
      jobs.push(job);
      return route.fulfill({ status: 201, json: job });
    }
    return route.fallback();
  });
  await page.route("**/api/schedule/e2e-job-2-1-334/runs*", (route: Route) => route.fulfill({ json: { runs: [] } }));
  await page.route("**/api/schedule/session-loops*", (route: Route) => route.fulfill({ json: { loops: [] } }));
}

/**
 * Land on Hooks with a full document load, then reach Schedule through the
 * side nav's client-side <Link>, so Back is an App Router traverse (the case
 * that used to drop the form), not a document navigation.
 */
async function openScheduleFromHooks(page: Page): Promise<void> {
  await page.goto("/hooks");
  await expect(page).toHaveURL(/\/hooks$/, { timeout: 15_000 });
  await page.getByTestId("sidenav-tile-nav.schedule").getByRole("link").click();
  await expect(page).toHaveURL(/\/schedule$/, { timeout: 15_000 });
  await expect(page.getByRole("button", { name: "New job" })).toBeVisible({ timeout: 15_000 });
}

const historyLength = (page: Page) => page.evaluate(() => window.history.length);

/** Collects every dialog; each is answered by `answer` (default: dismiss). */
function recordDialogs(page: Page, answer: () => "accept" | "dismiss" = () => "dismiss"): Dialog[] {
  const seen: Dialog[] = [];
  page.on("dialog", (dialog) => {
    seen.push(dialog);
    void (answer() === "accept" ? dialog.accept() : dialog.dismiss());
  });
  return seen;
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockSchedule(page);
});

test("Back asks before dropping a dirty new job; dismiss stays, accept leaves", async ({ page }) => {
  let reply: "accept" | "dismiss" = "dismiss";
  const dialogs = recordDialogs(page, () => reply);
  await openScheduleFromHooks(page);

  await page.getByRole("button", { name: "New job" }).click();
  const name = page.getByPlaceholder(NAME_PLACEHOLDER);
  await name.fill("Nightly dependency audit");
  // Let the dirty flag propagate and the sentinel entry land.
  await expect.poll(() => page.evaluate(() => Boolean(window.history.state?.__claudiusBackGuard))).toBe(true);
  const lengthWhileDirty = await historyLength(page);

  // Dismiss: still on Schedule, the typed name survives, no history churn.
  await page.goBack({ waitUntil: "commit" }).catch(() => null);
  await expect.poll(() => dialogs.length).toBe(1);
  expect(dialogs[0].type()).toBe("confirm");
  expect(dialogs[0].message()).toBe("Discard unsaved changes?");
  await page.waitForTimeout(500);
  await expect(page).toHaveURL(/\/schedule$/);
  await expect(name).toHaveValue("Nightly dependency audit");
  expect(await historyLength(page)).toBe(lengthWhileDirty);

  // Accept: lands on exactly the previous route (Hooks), not two back.
  reply = "accept";
  await page.goBack({ waitUntil: "commit" }).catch(() => null);
  await expect.poll(() => dialogs.length).toBe(2);
  expect(dialogs[1].message()).toBe("Discard unsaved changes?");
  await expect(page).toHaveURL(/\/hooks$/, { timeout: 15_000 });
  await page.waitForTimeout(500);
  await expect(page).toHaveURL(/\/hooks$/);
  expect(dialogs).toHaveLength(2);
});

test("an untouched new job form goes back without asking", async ({ page }) => {
  const dialogs = recordDialogs(page);
  await openScheduleFromHooks(page);
  const before = await historyLength(page);

  await page.getByRole("button", { name: "New job" }).click();
  await expect(page.getByPlaceholder(NAME_PLACEHOLDER)).toBeVisible();
  expect(await historyLength(page)).toBe(before);

  await page.goBack();
  await expect(page).toHaveURL(/\/hooks$/, { timeout: 15_000 });
  await page.waitForTimeout(300);
  expect(dialogs).toHaveLength(0);
});

test("saving removes the guard so one Back press leaves without asking", async ({ page }) => {
  const dialogs = recordDialogs(page);
  await openScheduleFromHooks(page);

  await page.getByRole("button", { name: "New job" }).click();
  await page.getByPlaceholder(NAME_PLACEHOLDER).fill("Plain job");
  await page.getByPlaceholder(PROMPT_PLACEHOLDER).fill("Say hi.");
  await expect.poll(() => page.evaluate(() => Boolean(window.history.state?.__claudiusBackGuard))).toBe(true);
  await page.getByRole("button", { name: "Save" }).click();
  // The sentinel is popped silently once the job is saved.
  await expect.poll(() => page.evaluate(() => Boolean(window.history.state?.__claudiusBackGuard))).toBe(false);
  await expect(page).toHaveURL(/\/schedule$/);

  await page.goBack();
  await expect(page).toHaveURL(/\/hooks$/, { timeout: 15_000 });
  await page.waitForTimeout(300);
  expect(dialogs).toHaveLength(0);
});

test("Cancel on a dirty form (confirmed) also drops the guard", async ({ page }) => {
  const dialogs = recordDialogs(page, () => "accept");
  await openScheduleFromHooks(page);

  await page.getByRole("button", { name: "New job" }).click();
  await page.getByPlaceholder(NAME_PLACEHOLDER).fill("Throwaway");
  await expect.poll(() => page.evaluate(() => Boolean(window.history.state?.__claudiusBackGuard))).toBe(true);
  await page.getByRole("button", { name: "Cancel" }).first().click();
  await expect.poll(() => dialogs.length).toBe(1);
  await expect(page.getByPlaceholder(NAME_PLACEHOLDER)).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => Boolean(window.history.state?.__claudiusBackGuard))).toBe(false);

  await page.goBack();
  await expect(page).toHaveURL(/\/hooks$/, { timeout: 15_000 });
  await page.waitForTimeout(300);
  expect(dialogs).toHaveLength(1);
});
