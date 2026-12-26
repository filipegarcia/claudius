import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, expect, type Page, type APIRequestContext, type Route } from "../helpers/test";
import { DEFAULT_ENABLED_KINDS } from "@/lib/shared/notifications";
import { activateClaudiusWorkspace } from "./helpers/workspace";

/**
 * Where a notification's jump lands, and which session is "on screen" for
 * the provider (rust/TODO.md U21p6i15, U21p6i17, U21p6i18, U15a4). Rows come
 * from `/api/notifications/dev-emit` (session rows, and scheduler run rows
 * with `runId` + `jobId`), so no SDK turn runs.
 *
 *   • U21p6i17: after a client-side move off the chat (the rail's Settings),
 *     the last chat's session is no longer on screen: its new row counts on
 *     the badge instead of being read on arrival.
 *   • U21p6i18: an OS popup clicked off the chat goes to that session's chat.
 *   • U21p6i15: a row of workspace Y, clicked while X's chat is open (another
 *     client deleted X, so the store reads Y), goes to Y's chat; X's chat
 *     never binds Y's session.
 *   • U15a4: a finished run's row opens the Schedule page with that job
 *     selected and that run open, scrolled into view.
 */

const SESSION_RE = /[?&]session=([0-9a-f-]{36})/i;

type Workspace = {
  id: string;
  rootPath: string;
  name: string;
  defaults?: {
    notifications?: { enabled?: boolean; enabledKinds?: string[] };
  };
};

async function listWorkspaces(
  req: APIRequestContext,
  baseURL: string | undefined,
): Promise<{ workspaces: Workspace[]; activeId: string | null }> {
  const res = await req.get(`${baseURL}/api/workspaces`);
  expect(res.ok()).toBeTruthy();
  return (await res.json()) as { workspaces: Workspace[]; activeId: string | null };
}

async function activeWorkspace(req: APIRequestContext, baseURL: string | undefined): Promise<Workspace> {
  const { workspaces, activeId } = await listWorkspaces(req, baseURL);
  const ws = workspaces.find((w) => w.id === activeId) ?? null;
  expect(ws, "no active workspace").toBeTruthy();
  return ws!;
}

async function waitForBoundSession(page: Page): Promise<string> {
  await page.waitForURL((url) => SESSION_RE.test(String(url)), { timeout: 30_000 });
  const m = page.url().match(SESSION_RE);
  expect(m).toBeTruthy();
  return m![1];
}

/** Notifications on, with `session_error` (opt-in) and the default kinds. */
async function enableKinds(req: APIRequestContext, baseURL: string | undefined, ws: Workspace): Promise<void> {
  const prev = ws.defaults?.notifications?.enabledKinds ?? DEFAULT_ENABLED_KINDS;
  const res = await req.patch(`${baseURL}/api/workspaces/${ws.id}`, {
    data: {
      defaults: {
        ...(ws.defaults ?? {}),
        notifications: {
          ...(ws.defaults?.notifications ?? {}),
          enabled: true,
          enabledKinds: Array.from(new Set([...prev, ...DEFAULT_ENABLED_KINDS, "session_error"])),
        },
      },
    },
  });
  expect(res.ok()).toBeTruthy();
}

/** Every workspace's unread cleared, so the badges start at zero. */
async function clearAllUnread(req: APIRequestContext, baseURL: string | undefined): Promise<void> {
  const { workspaces } = await listWorkspaces(req, baseURL);
  await Promise.all(
    workspaces.map((w) =>
      req.post(`${baseURL}/api/notifications/read-all`, { data: { workspaceId: w.id } }).catch(() => {
        // best-effort: a workspace with no DB yet
      }),
    ),
  );
}

async function devEmit(
  req: APIRequestContext,
  baseURL: string | undefined,
  data: Record<string, unknown>,
): Promise<void> {
  const res = await req.post(`${baseURL}/api/notifications/dev-emit`, { data });
  expect(res.ok(), `dev-emit ${JSON.stringify(data)}`).toBeTruthy();
}

/** The newest row of `kind` in `ws` whose body is `body`. */
async function rowId(
  req: APIRequestContext,
  baseURL: string | undefined,
  ws: string,
  body: string,
): Promise<string> {
  let id: string | null = null;
  await expect
    .poll(
      async () => {
        const r = await req.get(`${baseURL}/api/notifications?workspace=${ws}&limit=20`);
        if (!r.ok()) return null;
        const items = ((await r.json()) as { items: Array<{ id: string; body: string | null }> }).items;
        id = items.find((row) => row.body === body)?.id ?? null;
        return id;
      },
      { timeout: 10_000, message: `row "${body}" never landed` },
    )
    .not.toBeNull();
  return id!;
}

/** Opens the chat rail's drawer and clicks row `id`. */
async function clickDrawerRow(page: Page, id: string): Promise<void> {
  await page.getByTestId("notifications-drawer-trigger").click();
  const panel = page.getByTestId("notifications-drawer-panel");
  await expect(panel).toBeVisible();
  const row = panel.getByTestId(`notification-row-${id}`);
  await expect(row).toBeVisible({ timeout: 15_000 });
  // The row's text: the click bubbles to the row (its "Mark read" stops it).
  await row.getByTestId("notification-primary-text").click();
}

test.describe("Notifications: jump targets and the session on screen", () => {
  test("U21p6i17: off the chat, the last chat's new row counts on the badge", async ({
    page,
    request,
    baseURL,
  }) => {
    await activateClaudiusWorkspace(page);
    await page.goto("/");
    const sessionId = await waitForBoundSession(page);
    const ws = await activeWorkspace(request, baseURL);
    await enableKinds(request, baseURL, ws);
    await clearAllUnread(request, baseURL);

    // The rail's Settings: a client-side `<Link>`, no new document.
    await page.locator('a[href="/settings"]').first().click();
    await expect(page).toHaveURL(/\/settings(?:$|\?|\/)/, { timeout: 15_000 });
    await expect(page.locator('[data-pane-name="settings-main"]')).toBeVisible({ timeout: 10_000 });

    // A row for the session the chat bound. While the hook kept the chat's
    // session "on screen", the provider read this row on arrival.
    await devEmit(request, baseURL, {
      cwd: ws.rootPath,
      sessionId,
      event: { type: "error", message: "u21p6i17-off-chat" },
    });
    const id = await rowId(request, baseURL, ws.id, "u21p6i17-off-chat");
    const badge = page.getByTestId(`workspace-notification-badge-${ws.id}`);
    await expect(badge).toHaveText("1", { timeout: 15_000 });
    // The arrival auto-read would post `/read` right after the row's event:
    // give it the time it took, then the row must still be unread.
    await page.waitForTimeout(1_500);
    await expect(badge).toHaveText("1");
    const list = await request.get(`${baseURL}/api/notifications?workspace=${ws.id}&unreadOnly=1&limit=20`);
    const unread = ((await list.json()) as { items: Array<{ id: string }> }).items;
    expect(unread.map((r) => r.id)).toContain(id);

    await request.post(`${baseURL}/api/notifications/read-all`, { data: { workspaceId: ws.id } });
  });

  test("U21p6i18: an OS popup clicked off the chat opens that session's chat", async ({
    page,
    request,
    baseURL,
    isElectron,
  }) => {
    // The desktop app posts through the bridge, not `new Notification`.
    test.skip(isElectron, "drives the browser Notification API");
    // Capture the browser notifications the provider posts, granted.
    await page.addInitScript(() => {
      type Shown = { title: string; onclick: null | (() => void); close: () => void };
      const shown: Shown[] = [];
      class FakeNotification {
        static permission = "granted";
        static requestPermission = async () => "granted";
        title: string;
        onclick: null | (() => void) = null;
        constructor(title: string) {
          this.title = title;
          shown.push(this);
        }
        close() {}
      }
      (window as unknown as { Notification: unknown }).Notification = FakeNotification;
      (window as unknown as { __shownNotifications: Shown[] }).__shownNotifications = shown;
    });

    await activateClaudiusWorkspace(page);
    await page.goto("/");
    const sessionId = await waitForBoundSession(page);
    const ws = await activeWorkspace(request, baseURL);
    await enableKinds(request, baseURL, ws);
    await clearAllUnread(request, baseURL);

    await page.locator('a[href="/settings"]').first().click();
    await expect(page).toHaveURL(/\/settings(?:$|\?|\/)/, { timeout: 15_000 });
    await expect(page.locator('[data-pane-name="settings-main"]')).toBeVisible({ timeout: 10_000 });

    await devEmit(request, baseURL, {
      cwd: ws.rootPath,
      sessionId,
      event: { type: "error", message: "u21p6i18-popup" },
    });
    // Off the chat the session isn't on screen, so the popup is posted.
    await expect
      .poll(
        () =>
          page.evaluate(
            () => (window as unknown as { __shownNotifications: unknown[] }).__shownNotifications.length,
          ),
        { timeout: 15_000, message: "no OS notification posted off the chat" },
      )
      .toBeGreaterThan(0);

    // Its click: the window comes forward and the jump runs (`onClick: "jump"`),
    // a client-side move to the session's chat.
    await Promise.all([
      page.waitForURL(
        (u) => u.pathname === `/${ws.id}` && u.searchParams.get("session") === sessionId,
        { timeout: 15_000 },
      ),
      page.evaluate(() => {
        const shown = (window as unknown as { __shownNotifications: Array<{ onclick: null | (() => void) }> })
          .__shownNotifications;
        shown[shown.length - 1].onclick?.();
      }),
    ]);
    await expect(page.locator('[data-pane-name="settings-main"]')).toHaveCount(0);

    await request.post(`${baseURL}/api/notifications/read-all`, { data: { workspaceId: ws.id } });
  });

  test("U21p6i15: a row of Y clicked while X's chat is open goes to Y's chat", async ({
    page,
    request,
    baseURL,
  }) => {
    test.setTimeout(90_000);
    const before = await listWorkspaces(request, baseURL);
    const dirX = mkdtempSync(join(tmpdir(), "claudius-jump-X-"));
    const dirY = mkdtempSync(join(tmpdir(), "claudius-jump-Y-"));
    const create = async (name: string, rootPath: string): Promise<Workspace> => {
      const r = await page.request.post(`${baseURL}/api/workspaces`, { data: { name, rootPath } });
      expect(r.ok(), `creating ${name}`).toBeTruthy();
      return (await r.json()) as Workspace;
    };
    const x = await create(`jump-X-${Date.now()}`, dirX);
    const y = await create(`jump-Y-${Date.now()}`, dirY);
    const sessionOfY = "55555555-5555-4555-8555-555555555555";
    try {
      await enableKinds(request, baseURL, y);
      // X's chat, with a session bound.
      expect((await page.request.post(`${baseURL}/api/workspaces/${x.id}/select`)).ok()).toBeTruthy();
      await page.goto(`/${x.id}`);
      await waitForBoundSession(page);
      await expect(page.getByTestId("notifications-drawer-trigger")).toBeVisible({ timeout: 15_000 });

      // Another client deletes X; the store's workspace is now Y. The page
      // keeps X's chat (an id once seen stays mounted) and re-reads the list
      // on focus.
      expect((await request.delete(`${baseURL}/api/workspaces/${x.id}`)).ok()).toBeTruthy();
      expect((await page.request.post(`${baseURL}/api/workspaces/${y.id}/select`)).ok()).toBeTruthy();
      await page.evaluate(() => window.dispatchEvent(new Event("focus")));
      await expect(page.getByTestId(`workspace-hover-label-${x.id}`)).toHaveCount(0, { timeout: 15_000 });
      await expect(page).toHaveURL(new RegExp(`/${x.id}(\\?|$)`));
      await clearAllUnread(request, baseURL);

      await devEmit(request, baseURL, {
        cwd: y.rootPath,
        sessionId: sessionOfY,
        event: { type: "error", message: "u21p6i15-row-of-y" },
      });
      const id = await rowId(request, baseURL, y.id, "u21p6i15-row-of-y");
      // Y's chat with Y's session, not X's chat switched to it in place
      // (that kept the path `/<X>` and bound Y's session there).
      await Promise.all([
        page.waitForURL(
          (u) => u.pathname === `/${y.id}` && u.searchParams.get("session") === sessionOfY,
          { timeout: 15_000 },
        ),
        clickDrawerRow(page, id),
      ]);
      await expect(page).toHaveURL(new RegExp(`/${y.id}(\\?|$)`));
    } finally {
      if (before.activeId) {
        await page.request.post(`${baseURL}/api/workspaces/${before.activeId}/select`).catch(() => {});
      }
      for (const id of [x.id, y.id]) {
        await page.request.delete(`${baseURL}/api/workspaces/${id}`).catch(() => {});
      }
      for (const dir of [dirX, dirY]) {
        try {
          rmSync(dir, { recursive: true, force: true });
        } catch {
          // ignore
        }
      }
    }
  });

  test("U15a4: a finished run's row opens the Schedule page on that run", async ({
    page,
    request,
    baseURL,
  }) => {
    const now = Date.now();
    const job = (id: string, name: string) => ({
      id,
      name,
      cron: "0 3 * * *",
      prompt: "Summarize last night's CI runs.",
      cwd: process.cwd(),
      enabled: false,
      createdAt: now - 86_400_000,
      updatedAt: now - 86_400_000,
    });
    // The focused job is the second: the page's own pick is the first.
    const FIRST = job("e2e-jump-job-first", "First job");
    const JOB = job("e2e-jump-job", "Nightly build report");
    const RUNS = Array.from({ length: 40 }, (_, i) => ({
      id: `e2e-jump-run-${i}`,
      jobId: JOB.id,
      startedAt: now - (i + 1) * 3_600_000,
      endedAt: now - (i + 1) * 3_600_000 + 9_000,
      status: "success" as const,
      transcript: [{ type: "error", message: `transcript of run ${i}` }],
    }));
    // Near the end of the list, below the fold of the runs column.
    const TARGET = RUNS[36];
    await page.route("**/api/schedule", async (route: Route) => {
      if (route.request().method() !== "GET") return route.fallback();
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ jobs: [FIRST, JOB] }) });
    });
    await page.route(`**/api/schedule/${JOB.id}/runs*`, async (route: Route) => {
      if (route.request().method() !== "GET") return route.fallback();
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ runs: RUNS }) });
    });
    await page.route(`**/api/schedule/${FIRST.id}/runs*`, async (route: Route) => {
      if (route.request().method() !== "GET") return route.fallback();
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ runs: [] }) });
    });

    await activateClaudiusWorkspace(page);
    await page.goto("/");
    await waitForBoundSession(page);
    const ws = await activeWorkspace(request, baseURL);
    await enableKinds(request, baseURL, ws);
    await clearAllUnread(request, baseURL);

    // A scheduler run's row, as the scheduler records it at the run's end.
    await devEmit(request, baseURL, {
      cwd: ws.rootPath,
      runId: TARGET.id,
      jobId: JOB.id,
      event: { type: "run_finished", status: "success", note: "u15a4-run-row" },
    });
    const id = await rowId(request, baseURL, ws.id, "u15a4-run-row");
    await clickDrawerRow(page, id);

    await expect(page).toHaveURL(new RegExp(`/${ws.id}/schedule\\?job=${JOB.id}&run=${TARGET.id}$`), {
      timeout: 15_000,
    });
    // That job's detail, that run picked, highlighted and scrolled into view.
    await expect(page.getByRole("heading", { name: JOB.name })).toBeVisible({ timeout: 15_000 });
    const runRow = page.getByTestId(`run-row-${TARGET.id}`);
    await expect(runRow).toHaveAttribute("data-selected", "true");
    await expect(runRow).toBeInViewport();
    await expect(page.getByText("transcript of run 36", { exact: false })).toBeVisible();
    await expect(page.getByText("Pick a run.")).toHaveCount(0);

    // An unknown job just shows the page: the first job, no run picked.
    await page.goto(`/${ws.id}/schedule?job=e2e-nope&run=${TARGET.id}`);
    await expect(page.getByRole("heading", { name: FIRST.name })).toBeVisible({ timeout: 15_000 });
    await expect(page.locator('[data-selected="true"]')).toHaveCount(0);

    await request.post(`${baseURL}/api/notifications/read-all`, { data: { workspaceId: ws.id } });
  });
});
