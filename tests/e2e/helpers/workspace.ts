import { type Page } from "../../helpers/test";

type WorkspaceSummary = { id: string; name: string; rootPath: string };

/**
 * Ensure a "claudius" workspace exists and is the active one.
 *
 * Claudius no longer auto-seeds a workspace on first run (a fresh install
 * lands on `/welcome`), so tests that need the chrome to reflect this
 * project must create the workspace themselves. This helper is idempotent:
 * it reuses an existing workspace named "claudius" (or one whose rootPath is
 * the repo cwd) and only POSTs a new one when none is found. Either way it
 * selects the workspace so the side nav and tab strip render against it.
 *
 * Centralized here (rather than copy-pasted per spec) so the create-if-missing
 * behavior stays consistent across the marketing-screenshot suites.
 */
export async function activateClaudiusWorkspace(page: Page): Promise<void> {
  const cwd = process.cwd();
  const list = await page.request
    .get("/api/workspaces")
    .then((r) => r.json() as Promise<{ workspaces: WorkspaceSummary[] }>);
  let ws =
    list.workspaces.find((w) => w.name === "claudius") ??
    list.workspaces.find((w) => w.rootPath === cwd);
  if (!ws) {
    const created = await page.request.post("/api/workspaces", {
      data: { name: "claudius", rootPath: cwd },
    });
    if (!created.ok()) {
      throw new Error(
        `Failed to create the "claudius" workspace (rootPath=${cwd}): HTTP ${created.status()}`,
      );
    }
    ws = (await created.json()) as WorkspaceSummary;
  }
  await page.request.post(`/api/workspaces/${ws.id}/select`);
}

/**
 * Clear the active workspace's saved active tab, so the next load of `/`
 * opens a new, bound session (`?session=` in the URL).
 *
 * Since U23b a tab restored from the saved active id rests on its transcript
 * when the server no longer holds its session, instead of resuming it. Specs
 * share the e2e server, so `/` would otherwise restore whatever tab the
 * previous test left active; in CI that session is gone (the CLI refuses to
 * run as root there) and the tab rests with no `?session=`.
 */
export async function clearActiveTab(page: Page): Promise<void> {
  const r = await page.request.get("/api/workspaces");
  if (!r.ok()) throw new Error(`GET /api/workspaces: ${r.status()}`);
  const { activeId } = (await r.json()) as { activeId?: string };
  const scope = activeId ? `?workspaceId=${encodeURIComponent(activeId)}` : "";
  const put = await page.request.put(`/api/sessions/open-tabs${scope}`, {
    data: { activeId: null },
  });
  if (!put.ok()) throw new Error(`PUT /api/sessions/open-tabs: ${put.status()}`);
}
