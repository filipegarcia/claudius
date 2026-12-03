/**
 * Claude Code 2.1.335 parity — "Fixed `claude plugin list` and VS Code's
 * Manage plugins showing the wrong on or off state for a plugin that managed
 * settings decide" + "Added `requiredByOrganization` to `claude plugin list
 * --json` for plugins your organization requires".
 *
 * Claudius's plugins page read `enabledPlugins` from the user / project /
 * local files only, so a managed `true`/`false` was invisible and the
 * "enabled here" toggle flipped a value the engine ignores. GET /api/plugins
 * now returns `managedPlugins` (plugin id → org decision); the row shows a
 * "Required by organization" / "Disabled by organization" badge, the
 * effective state, and a locked toggle.
 *
 * `/api/plugins` is mocked — nothing is written to disk. Three installed
 * plugins: one the org requires (off in user settings), one the org disables
 * (on in user settings), and an ordinary one for contrast.
 *
 * Screenshot target: docs/cc-parity/2.1.335/plugin-org-badge.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.335");
mkdirSync(SHOTS_DIR, { recursive: true });

const REQUIRED_ID = "secscan@corp-mkt";
const DISABLED_ID = "autopush@corp-mkt";
const FREE_ID = "formatter@test-mkt";

function emptyScope(scope: string, path: string) {
  return {
    scope,
    path,
    enabledPlugins: {},
    extraKnownMarketplaces: [],
    strictKnownMarketplaces: [],
    blockedMarketplaces: [],
    legacyExtra: false,
    pluginConfigs: {},
  };
}

function installed(name: string, source: string, description: string) {
  return {
    name,
    source,
    path: `/home/user/.claude/plugins/cache/${source.split("@")[1]}/${name}`,
    version: "1.2.0",
    description,
  };
}

async function mockPluginsBackend(page: Page, posts: Array<Record<string, unknown>>): Promise<void> {
  await page.route(
    (url) => url.pathname === "/api/plugins",
    async (route: Route) => {
      const req = route.request();
      if (req.method() === "POST") {
        posts.push(req.postDataJSON() as Record<string, unknown>);
        return route.fulfill({ status: 200, contentType: "application/json", body: "{}" });
      }
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          cwd: process.cwd(),
          scopes: [
            {
              ...emptyScope("user", "/home/user/.claude/settings.json"),
              // The files say the opposite of what the org decides.
              enabledPlugins: { [REQUIRED_ID]: false, [DISABLED_ID]: true, [FREE_ID]: true },
            },
            emptyScope("project", "/home/user/acme/.claude/settings.json"),
            emptyScope("local", "/home/user/acme/.claude/settings.local.json"),
          ],
          managedPlugins: { [REQUIRED_ID]: true, [DISABLED_ID]: false },
          installed: [
            installed("secscan", REQUIRED_ID, "Scans every diff for leaked secrets."),
            installed("autopush", DISABLED_ID, "Pushes the branch after each commit."),
            installed("formatter", FREE_ID, "Formats files on save."),
          ],
          installedError: null,
          pluginErrors: [],
        }),
      });
    },
  );
  await page.route("**/api/plugins/available", async (route: Route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ plugins: [] }) }),
  );
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify([]) });
  });
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("plugins decided by managed settings show an org badge, the effective state, and a locked toggle", async ({
  page,
}) => {
  const posts: Array<Record<string, unknown>> = [];
  await mockPluginsBackend(page, posts);
  await page.goto("/plugins");

  const row = (id: string) => page.locator(`[data-testid="plugin-row"][data-plugin-id="${id}"]`);
  await expect(row(REQUIRED_ID)).toBeVisible({ timeout: 15_000 });

  // Org requires it: badge, checked (although user settings say false), locked.
  const required = row(REQUIRED_ID);
  await expect(required.getByTestId("plugin-org-badge")).toHaveText("Required by organization");
  await expect(required.getByTestId("plugin-org-badge")).toHaveAttribute("data-decision", "required");
  const requiredToggle = required.getByTestId("plugin-enabled-toggle");
  await expect(requiredToggle).toBeChecked();
  await expect(requiredToggle).toBeDisabled();
  // The label names whose state the checkbox shows, and the badge describes it.
  await expect(requiredToggle.locator("xpath=..")).toHaveText("on (organization)");
  await expect(requiredToggle).toHaveAccessibleDescription("Required by organization");

  // Org disables it: badge, unchecked (although user settings say true), locked.
  const disabled = row(DISABLED_ID);
  await expect(disabled.getByTestId("plugin-org-badge")).toHaveText("Disabled by organization");
  await expect(disabled.getByTestId("plugin-org-badge")).toHaveAttribute("data-decision", "disabled");
  const disabledToggle = disabled.getByTestId("plugin-enabled-toggle");
  await expect(disabledToggle).not.toBeChecked();
  await expect(disabledToggle).toBeDisabled();
  await expect(disabledToggle.locator("xpath=..")).toHaveText("off (organization)");
  await expect(disabledToggle).toHaveAccessibleDescription("Disabled by organization");
  // The tooltip explains why the toggle is locked.
  await expect(disabledToggle.locator("xpath=..")).toHaveAttribute(
    "title",
    /managed settings disable this plugin/,
  );

  // An ordinary plugin is unaffected.
  const free = row(FREE_ID);
  await expect(free.getByTestId("plugin-org-badge")).toHaveCount(0);
  await expect(free.getByTestId("plugin-enabled-toggle")).toBeChecked();
  await expect(free.getByTestId("plugin-enabled-toggle")).toBeEnabled();
  await expect(free.getByTestId("plugin-enabled-toggle").locator("xpath=..")).toHaveText("enabled here");

  // A forced click on a locked toggle sends nothing.
  await requiredToggle.click({ force: true });
  await page.waitForTimeout(300);
  expect(posts.filter((p) => p.kind === "toggle")).toHaveLength(0);

  await required.evaluate((el) => el.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(300);
  await page.screenshot({ path: resolve(SHOTS_DIR, "plugin-org-badge.png"), fullPage: false });
});
