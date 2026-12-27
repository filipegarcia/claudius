/**
 * CC 2.1.353 parity — "Changed desktop notifications on most claude.ai
 * accounts to show the session's name and the start of Claude's reply; to
 * hide them, turn off 'Show previews in local notifications' in `/config`".
 *
 * Claudius builds its own "Claude finished a turn" notification
 * (`lib/server/notification-bus.ts`). Its body now carries the start of the
 * reply after the session name, and the workspace settings page's
 * Notifications section has a "Show previews in notifications" toggle
 * (default on) that persists `defaults.notifications.showPreviews`.
 *
 * Drives the real `/api/workspaces` (a scratch workspace in a temp folder)
 * and the real workspace settings page.
 *
 * Screenshot target: docs/cc-parity/2.1.353/notification-previews.png
 */
import { mkdirSync, promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test, expect } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.353");
mkdirSync(SHOTS_DIR, { recursive: true });

type WorkspaceSummary = { id: string; defaults?: { notifications?: { showPreviews?: boolean } } };

test("workspace settings toggle reply previews in notifications", async ({ page, baseURL }) => {
  const root = await fs.mkdtemp(join(tmpdir(), "claudius-e2e-notify-previews-"));
  const created = await page.request.post(`${baseURL}/api/workspaces`, {
    data: { name: `notify-previews-${Date.now()}`, rootPath: root },
  });
  expect(created.ok()).toBeTruthy();
  const ws = (await created.json()) as WorkspaceSummary;
  try {
    await page.request.post(`${baseURL}/api/workspaces/${ws.id}/select`);
    await page.goto(`/${ws.id}/workspace`);

    const toggle = page.getByTestId("notify-show-previews");
    await expect(toggle).toBeVisible({ timeout: 30_000 });
    // Default on, like Claude Code.
    await expect(toggle).toBeChecked();
    const row = page.locator("label").filter({ has: toggle });
    await expect(row).toContainText("Show previews in notifications");
    await expect(row).toContainText("the session name and the start of Claude's reply");

    // Turning it off makes the form dirty and saves `showPreviews: false`.
    const save = page.getByTestId("workspace-save");
    await expect(async () => {
      await toggle.uncheck();
      await expect(toggle).not.toBeChecked({ timeout: 1_000 });
      await expect(save).toBeEnabled({ timeout: 1_000 });
    }).toPass({ timeout: 15_000 });

    // Centre the Notifications card: the sticky save bar covers the fold.
    await toggle.evaluate((el) => el.scrollIntoView({ block: "center" }));
    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "notification-previews.png"), fullPage: false });

    await save.click();
    await expect(page.getByText("Saved.")).toBeVisible({ timeout: 10_000 });

    const list = (await (await page.request.get(`${baseURL}/api/workspaces`)).json()) as {
      workspaces: WorkspaceSummary[];
    };
    const saved = list.workspaces.find((w) => w.id === ws.id);
    expect(saved?.defaults?.notifications?.showPreviews).toBe(false);

    // A reload hydrates the saved value.
    await page.reload();
    await expect(page.getByTestId("notify-show-previews")).not.toBeChecked({ timeout: 30_000 });
  } finally {
    await page.request.delete(`${baseURL}/api/workspaces/${ws.id}`);
    await fs.rm(root, { recursive: true, force: true });
  }
});
