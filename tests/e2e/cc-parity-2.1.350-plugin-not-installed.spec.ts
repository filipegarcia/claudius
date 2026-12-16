/**
 * Claude Code 2.1.349 — "Changed interactive sessions to stop loading
 * uninstalled plugins from a project's `enabledPlugins` …" and "[VSCode] Fixed
 * the Plugins dialog offering no Install button for a plugin that is installed
 * only for another project".
 *
 * Claudius's `/plugins` page used to treat any ref *enabled* in any settings
 * scope as installed, so a cloned repo that enables a plugin this machine
 * never installed showed a green "installed" pill and no Install button. Now
 * only refs the live session actually loaded (or that a scope explicitly
 * disables) count as installed. The Installed list's existing "configured but
 * not installed" badge already flags the row; this spec pins that the two
 * lists now agree.
 *
 * Screenshot target: docs/cc-parity/2.1.350/plugin-not-installed.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.350");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "dddddddd-1111-2222-3333-000002350plg";

const scope = (s: string, path: string, enabledPlugins: Record<string, unknown>) => ({
  scope: s,
  path,
  enabledPlugins,
  extraKnownMarketplaces: [],
  strictKnownMarketplaces: [],
  blockedMarketplaces: [],
});

async function mockPluginsBackend(page: Page): Promise<void> {
  await page.route("**/api/plugins?*", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        cwd: process.cwd(),
        scopes: [
          scope("user", "~/.claude/settings.json", {
            "frontend-design@claude-plugins-official": true,
            "pr-review-toolkit@claude-plugins-official": false,
          }),
          // The cloned repo's project settings enable a plugin this machine
          // never installed.
          scope("project", ".claude/settings.json", { "security-guidance@claude-plugins-official": true }),
          scope("local", ".claude/settings.local.json", {}),
        ],
        // The live session loaded only frontend-design.
        installed: [
          {
            name: "frontend-design",
            path: "/home/user/.claude/plugins/marketplaces/claude-plugins-official/frontend-design",
            source: "frontend-design@claude-plugins-official",
          },
        ],
        installedLive: true,
        installedError: null,
      }),
    });
  });

  await page.route("**/api/plugins/available", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        plugins: [
          { marketplace: "claude-plugins-official", name: "frontend-design", description: "Distinctive, production-grade frontend interfaces." },
          { marketplace: "claude-plugins-official", name: "pr-review-toolkit", description: "Specialised PR review agents." },
          { marketplace: "claude-plugins-official", name: "security-guidance", description: "Warns about risky patterns while editing." },
        ],
      }),
    });
  });

  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify([{ id: FAKE_SESSION_ID, cwd: process.cwd() }]),
    });
  });
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("Plugins enabled in settings but not installed (CC 2.1.349 parity)", () => {
  test("offers Install for an enabled-but-unloaded plugin and badges its row", async ({ page }) => {
    await mockPluginsBackend(page);
    const inputPost = page.waitForRequest(
      (req) => req.url().includes(`/api/sessions/${FAKE_SESSION_ID}/input`) && req.method() === "POST",
    );
    await page.route(`**/api/sessions/${FAKE_SESSION_ID}/input`, (route: Route) =>
      route.fulfill({ status: 200, contentType: "application/json", body: "{}" }),
    );

    await page.goto("/plugins");

    // Installed list: the project-enabled plugin the session didn't load is flagged.
    const unloaded = page.locator('[data-testid="plugin-row"][data-plugin-id="security-guidance@claude-plugins-official"]');
    await expect(unloaded).toBeVisible({ timeout: 15_000 });
    await expect(unloaded.getByTestId("plugin-not-installed")).toHaveText(/configured but not installed/);
    // The loaded plugin carries no such badge.
    const loaded = page.locator('[data-testid="plugin-row"][data-plugin-id="frontend-design@claude-plugins-official"]');
    await expect(loaded.getByTestId("plugin-not-installed")).toHaveCount(0);

    // Available list: Install is offered for the unloaded one; the loaded and
    // the explicitly disabled ones still read "installed".
    const available = page.locator("li", { hasText: "Warns about risky patterns" });
    const installBtn = available.getByRole("button", { name: /Install/ });
    await expect(installBtn).toBeEnabled();
    await expect(page.locator("li", { hasText: "Distinctive, production-grade" }).getByText("installed", { exact: true })).toBeVisible();
    await expect(page.locator("li", { hasText: "Specialised PR review agents" }).getByText("installed", { exact: true })).toBeVisible();

    await unloaded.scrollIntoViewIfNeeded();
    await page.waitForTimeout(150);
    await page.screenshot({ path: resolve(SHOTS_DIR, "plugin-not-installed.png"), fullPage: false });

    await installBtn.click();
    const req = await inputPost;
    expect(JSON.parse(req.postData() ?? "{}")).toMatchObject({
      text: "/plugin install security-guidance@claude-plugins-official",
    });
  });
});
