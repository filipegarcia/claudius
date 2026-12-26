import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, expect, type Page } from "../helpers/test";

/**
 * rust/TODO.md U21p6b11 and U21p6b8 — the workspace pages act on the route's
 * workspace id, never the store's `activeId`.
 *
 * Another client deletes workspace X while one of its pages is open. The
 * guard keeps the page mounted (`WorkspaceIdGuard`'s `seenId`), and
 * `useWorkspaces`' `activeId` falls back to another workspace Y. The Files,
 * Workspace and Git pages used to read `activeId`, so under X's URL they
 * refilled with Y's data and saved, renamed or deleted it: Files PUT X's open
 * draft to Y's file of the same path, the Workspace page's Save PATCHed Y and
 * its Delete deleted Y. Now each shows "No active workspace." and writes
 * nothing anywhere.
 *
 * "Another client" is a request outside the page (`page.request`); the page
 * learns of it on its next list re-read, which a window `focus` triggers
 * (`useWorkspaces`' refresh listeners).
 */

type Ws = { id: string; root: string };

async function createWorkspace(page: Page, baseURL: string | undefined, name: string): Promise<Ws> {
  const root = mkdtempSync(join(tmpdir(), `claudius-route-id-${name}-`));
  writeFileSync(join(root, "README.md"), `# ${name}\n`);
  const r = await page.request.post(`${baseURL}/api/workspaces`, {
    data: { name: `route-id-${name}-${Date.now()}`, rootPath: root },
  });
  expect(r.ok(), `creating workspace ${name}`).toBeTruthy();
  const { id } = (await r.json()) as { id: string };
  return { id, root };
}

/** Re-pins the seeded "claudius" workspace, then drops the scratch ones. */
async function cleanUp(page: Page, baseURL: string | undefined, all: Ws[]) {
  const list = (await page.request
    .get(`${baseURL}/api/workspaces`)
    .then((res) => res.json())
    .catch(() => ({ workspaces: [] }))) as { workspaces: Array<{ id: string; name: string }> };
  const claudius = list.workspaces.find((w) => w.name === "claudius");
  if (claudius) await page.request.post(`${baseURL}/api/workspaces/${claudius.id}/select`).catch(() => {});
  for (const ws of all) {
    await page.request.delete(`${baseURL}/api/workspaces/${ws.id}`).catch(() => {});
    rmSync(ws.root, { recursive: true, force: true });
  }
}

/** Another client deletes `x`; this window's list re-read drops it. */
async function deleteElsewhere(page: Page, baseURL: string | undefined, x: Ws) {
  const r = await page.request.delete(`${baseURL}/api/workspaces/${x.id}`);
  expect(r.ok(), "deleting X from another client").toBeTruthy();
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
}

/** Every request the page sends to a workspace's API, from now on. */
function recordWorkspaceRequests(page: Page): Array<{ method: string; path: string }> {
  const seen: Array<{ method: string; path: string }> = [];
  page.on("request", (req) => {
    const path = new URL(req.url()).pathname;
    if (path.startsWith("/api/workspaces/")) seen.push({ method: req.method(), path });
  });
  return seen;
}

test.describe("Workspace pages act on the route's workspace (U21p6b11, U21p6b8)", () => {
  test("Files drops X's open file once X is deleted elsewhere, and writes nothing under Y", async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(60_000);
    const x = await createWorkspace(page, baseURL, "x");
    const y = await createWorkspace(page, baseURL, "y");
    try {
      // Y is the store's choice, so `activeId` falls back to it once X goes.
      await page.request.post(`${baseURL}/api/workspaces/${y.id}/select`);
      await page.goto(`/${x.id}/files?path=README.md`);
      const editor = page.locator("#files-editor-textarea");
      await expect(editor).toHaveValue("# x\n", { timeout: 15_000 });
      await editor.fill("# draft written on X's page\n");
      await expect(page.getByTestId("files-dirty")).toBeVisible();

      const requests = recordWorkspaceRequests(page);
      await deleteElsewhere(page, baseURL, x);

      const aside = page.locator("main[data-pane-name='files-main'] aside");
      await expect(aside).toContainText("No active workspace.", { timeout: 10_000 });
      await expect(page.getByText("Pick a file to view or edit.")).toBeVisible();
      await expect(editor).toHaveCount(0);
      await expect(page.getByTestId("files-save")).toHaveCount(0);
      await expect(page.getByTitle("New file")).toBeDisabled();
      await expect(page).toHaveURL(new RegExp(`/${x.id}/files`));

      // ⌘S / Ctrl+S on the page: there is no open file to save.
      await page.keyboard.press("ControlOrMeta+s");
      await page.waitForTimeout(500);

      expect(
        requests.filter((r) => r.path.startsWith(`/api/workspaces/${y.id}/`)),
        "nothing read from or written to Y",
      ).toEqual([]);
      expect(
        requests.filter((r) => r.path.endsWith("/files") && r.method !== "GET"),
        "no save, delete, rename or create",
      ).toEqual([]);
      expect(readFileSync(join(y.root, "README.md"), "utf8")).toBe("# y\n");
      expect(readFileSync(join(x.root, "README.md"), "utf8")).toBe("# x\n");
    } finally {
      await cleanUp(page, baseURL, [x, y]);
    }
  });

  test("the Workspace page shows 'No active workspace.' and can't save or delete Y", async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(60_000);
    const x = await createWorkspace(page, baseURL, "x");
    const y = await createWorkspace(page, baseURL, "y");
    try {
      await page.request.post(`${baseURL}/api/workspaces/${y.id}/select`);
      const before = (await page.request
        .get(`${baseURL}/api/workspaces`)
        .then((r) => r.json())) as { workspaces: Array<{ id: string; name: string; rootPath: string }> };
      const yBefore = before.workspaces.find((w) => w.id === y.id);
      expect(yBefore).toBeTruthy();

      await page.goto(`/${x.id}/workspace`);
      await expect(page.getByTestId("workspace-root-input")).toHaveValue(x.root, { timeout: 15_000 });

      const requests = recordWorkspaceRequests(page);
      await deleteElsewhere(page, baseURL, x);

      const main = page.locator("main[data-pane-name='workspace-main']");
      await expect(main).toContainText("No active workspace.", { timeout: 10_000 });
      // Not refilled with Y's settings: no form, no Save, no Delete.
      await expect(page.getByTestId("workspace-root-input")).toHaveCount(0);
      await expect(page.getByTestId("workspace-save")).toHaveCount(0);
      await expect(main.getByText("Delete workspace")).toHaveCount(0);
      await expect(page).toHaveURL(new RegExp(`/${x.id}/workspace`));
      await page.waitForTimeout(500);

      expect(
        requests.filter((r) => r.method !== "GET"),
        "no PATCH, DELETE or upload against any workspace",
      ).toEqual([]);
      const after = (await page.request
        .get(`${baseURL}/api/workspaces`)
        .then((r) => r.json())) as { workspaces: Array<{ id: string; name: string; rootPath: string }> };
      const yAfter = after.workspaces.find((w) => w.id === y.id);
      expect(yAfter, "Y is still there").toBeTruthy();
      expect(yAfter?.name).toBe(yBefore?.name);
      expect(yAfter?.rootPath).toBe(yBefore?.rootPath);
    } finally {
      await cleanUp(page, baseURL, [x, y]);
    }
  });

  test("the Git page shows 'No active workspace.' and runs nothing in Y", async ({ page, baseURL }) => {
    test.setTimeout(60_000);
    const x = await createWorkspace(page, baseURL, "x");
    const y = await createWorkspace(page, baseURL, "y");
    try {
      await page.request.post(`${baseURL}/api/workspaces/${y.id}/select`);
      await page.goto(`/${x.id}/git`);
      // A plain folder: the status answers "not a repository" for X.
      await expect(page.getByText("This workspace isn't a git repository.")).toBeVisible({ timeout: 15_000 });

      const requests = recordWorkspaceRequests(page);
      await deleteElsewhere(page, baseURL, x);

      await expect(page.locator("main[data-pane-name='git-main']")).toContainText("No active workspace.", {
        timeout: 10_000,
      });
      await expect(page).toHaveURL(new RegExp(`/${x.id}/git`));
      // Past a status poll (4 s): X's poll stopped, and none started for Y.
      await page.waitForTimeout(5_000);
      expect(
        requests.filter((r) => r.path.startsWith(`/api/workspaces/${y.id}/`)),
        "no git request against Y",
      ).toEqual([]);
    } finally {
      await cleanUp(page, baseURL, [x, y]);
    }
  });
});
