/**
 * CC 2.1.354 — "Fixed /permissions sometimes showing none of a project's
 * saved rules in an open session".
 *
 * Claudius's /permissions page (`usePermissions`) called
 * `/api/settings/permissions` with no `cwd`, so the route resolved the
 * Project and Local scopes against the server's `process.cwd()` — the app
 * folder in the packaged build — and showed none of the workspace's saved
 * rules (and wrote new ones to the wrong file). The e2e server's cwd IS the
 * repo, so this spec opens a workspace rooted somewhere else (a temp dir) and
 * asserts the GET and every POST carry that root.
 *
 * GET/POST `/api/settings/permissions` are mocked, so no settings file is
 * touched. The workspace is removed and "claudius" re-selected afterwards.
 *
 * Screenshot target: docs/cc-parity/2.1.355/permissions-workspace-rules.png
 */
import { mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.355");
mkdirSync(SHOTS_DIR, { recursive: true });

const EMPTY_RULES = { allow: [], ask: [], deny: [] };
const SAVED_RULE = "Bash(npm run test:*)";
const NEW_RULE = "Read(./docs/**)";

test("/permissions reads and writes the active workspace's rules, not the server folder's", async ({ page }) => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "claudius-perm-ws-")));
  const created = await page.request.post("/api/workspaces", { data: { name: "Perm rules ws", rootPath: root } });
  expect(created.ok()).toBe(true);
  const ws = (await created.json()) as { id: string; rootPath: string };

  try {
    await page.request.post(`/api/workspaces/${ws.id}/select`);

    const gets: URL[] = [];
    const posts: Array<Record<string, unknown>> = [];
    await page.route("**/api/settings/permissions**", async (route: Route) => {
      const req = route.request();
      if (req.method() === "GET") {
        const url = new URL(req.url());
        gets.push(url);
        // Only the workspace's own settings hold the saved rule.
        const own = url.searchParams.get("cwd") === ws.rootPath;
        return route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({
            user: EMPTY_RULES,
            project: own ? { allow: [SAVED_RULE], ask: [], deny: [] } : EMPTY_RULES,
            local: EMPTY_RULES,
          }),
        });
      }
      if (req.method() === "POST") {
        posts.push(req.postDataJSON() as Record<string, unknown>);
        return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
      }
      return route.fallback();
    });
    await page.route("**/api/sessions**", async (route: Route) => {
      if (route.request().method() === "GET") {
        return route.fulfill({ status: 200, contentType: "application/json", body: "[]" });
      }
      return route.fallback();
    });

    await page.goto(`/${ws.id}/permissions`);

    // The workspace's saved project rule shows.
    await expect(page.getByText(SAVED_RULE)).toBeVisible({ timeout: 20_000 });
    expect(gets.length).toBeGreaterThan(0);
    expect(gets.every((u) => u.searchParams.get("cwd") === ws.rootPath)).toBe(true);

    // A new rule is written to the same workspace.
    const allow = page.getByPlaceholder("add rule").nth(0);
    await allow.fill(NEW_RULE);
    await allow.press("Enter");
    await expect.poll(() => posts.length).toBe(1);
    expect(posts[0]).toMatchObject({ scope: "project", cwd: ws.rootPath, ruleDelta: { kind: "allow", add: [NEW_RULE] } });

    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "permissions-workspace-rules.png"), fullPage: false });
  } finally {
    await page.request.delete(`/api/workspaces/${ws.id}`).catch(() => undefined);
    await activateClaudiusWorkspace(page).catch(() => undefined);
    rmSync(root, { recursive: true, force: true });
  }
});
