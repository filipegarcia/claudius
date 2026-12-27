/**
 * U23b — a restored tab rests until the user acts.
 *
 * Opening the app on a workspace (no `?session=`) restores the strip's
 * last-active tab. When the server doesn't hold that session, the chat used
 * to resume it at once (`POST /api/sessions { resume }`), spawning a CLI the
 * user hadn't asked for — and, with the session live in another Claudius
 * process, a second CLI appending to its transcript (U23). Now the tab rests:
 * its transcript is read off disk, nothing posts the resume and nothing polls
 * `/context` (which resumes server-side), and the first send resumes it with
 * exactly one POST.
 *
 * Runs against the real backend: the session is created by loading the app,
 * then evicted from memory with the dev-reap endpoint (the idle reaper's
 * path), so the next load finds it only in the saved strip.
 */

import { test, expect, type Page, type Request } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SESSION_RE = /[?&]session=([0-9a-f-]{36})/i;

async function waitForBoundSession(page: Page): Promise<string> {
  await page.waitForURL(SESSION_RE, { timeout: 30_000 });
  const id = page.url().match(SESSION_RE)?.[1];
  expect(id).toMatch(/^[0-9a-f-]{36}$/i);
  return id!;
}

async function activeWorkspaceId(page: Page): Promise<string> {
  const r = await page.request.get("/api/workspaces");
  const data = (await r.json()) as {
    workspaces: Array<{ id: string; name: string; rootPath: string }>;
    activeId?: string;
  };
  const ws =
    data.workspaces.find((w) => w.id === data.activeId) ??
    data.workspaces.find((w) => w.name === "claudius") ??
    data.workspaces.find((w) => w.rootPath === process.cwd());
  expect(ws, "an active workspace").toBeTruthy();
  return ws!.id;
}

/** The `POST /api/sessions` bodies the page sends from now on. */
function watchCreates(page: Page): string[] {
  const bodies: string[] = [];
  page.on("request", (r: Request) => {
    if (r.method() === "POST" && new URL(r.url()).pathname === "/api/sessions") {
      bodies.push(r.postData() ?? "");
    }
  });
  return bodies;
}

/** The `/context` polls the page makes for `id` from now on. */
function watchContextPolls(page: Page, id: string): string[] {
  const urls: string[] = [];
  page.on("request", (r: Request) => {
    if (new URL(r.url()).pathname === `/api/sessions/${id}/context`) urls.push(r.url());
  });
  return urls;
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a reload on a saved tab the server doesn't hold rests until the first send", async ({ page }) => {
  test.setTimeout(90_000);
  const wsId = await activeWorkspaceId(page);
  await page.request.put(`/api/sessions/open-tabs?workspaceId=${wsId}`, {
    data: { tabs: [], activeId: null },
  });

  // A session the strip saves as its active tab.
  await page.goto(`/${wsId}`);
  const id = await waitForBoundSession(page);
  await expect
    .poll(
      async () => {
        const r = await page.request.get(`/api/sessions/open-tabs?workspaceId=${wsId}`);
        return ((await r.json()) as { activeId?: string | null }).activeId ?? null;
      },
      { timeout: 15_000 },
    )
    .toBe(id);

  // The server lets go of it (as after a restart or the idle reaper).
  const reaped = await page.request.post(`/api/sessions/${id}/dev-reap`);
  expect(reaped.ok(), "dev-reap should succeed").toBeTruthy();

  // Open the workspace again, with no `?session=`: the saved tab is restored.
  const creates = watchCreates(page);
  const polls = watchContextPolls(page, id);
  await page.goto(`/${wsId}`);
  await expect(page.locator(`[data-testid="session-tab"][data-tab-id="${id}"]`)).toBeVisible({
    timeout: 15_000,
  });
  // Long enough for the old boot's resume POST and the context watcher's
  // first poll (1.5 s after the session is set) to have gone out.
  await page.waitForTimeout(3_000);
  expect(creates, "no resume until the user acts").toEqual([]);
  expect(polls, "no /context poll on a resting tab").toEqual([]);
  // Resting isn't bound: the URL doesn't name it, so another reload rests too.
  expect(page.url()).not.toMatch(SESSION_RE);
  await expect(page.locator('[data-testid="tab-claim-banner"]')).toHaveCount(0);

  // The first send wakes it: exactly one resume of this session.
  const composer = page.locator("textarea").first();
  await composer.click();
  await composer.fill("hello again");
  await composer.press("Enter");
  await expect.poll(() => creates.length, { timeout: 15_000 }).toBe(1);
  // (A workspace chat also names its workspace: `workspaceId`.)
  const body = JSON.parse(creates[0]) as Record<string, unknown>;
  expect(body.resume).toBe(id);
  expect(body).not.toHaveProperty("takeover");
  expect(await waitForBoundSession(page)).toBe(id);
  await page.waitForTimeout(500);
  expect(creates).toHaveLength(1);
});

test("a saved tab the server still holds resumes at once", async ({ page }) => {
  test.setTimeout(60_000);
  const wsId = await activeWorkspaceId(page);
  await page.goto(`/${wsId}`);
  const id = await waitForBoundSession(page);
  await expect
    .poll(
      async () => {
        const r = await page.request.get(`/api/sessions/open-tabs?workspaceId=${wsId}`);
        return ((await r.json()) as { activeId?: string | null }).activeId ?? null;
      },
      { timeout: 15_000 },
    )
    .toBe(id);

  // Still live server-side: resuming it starts no CLI, so the boot binds it
  // (a reload mid-turn reattaches to the running turn at once).
  const creates = watchCreates(page);
  await page.goto(`/${wsId}`);
  expect(await waitForBoundSession(page)).toBe(id);
  await expect.poll(() => creates.length, { timeout: 15_000 }).toBe(1);
  expect((JSON.parse(creates[0]) as Record<string, unknown>).resume).toBe(id);
});
