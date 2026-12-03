/**
 * CC 2.1.336 parity — "Improved `/plugin` to stop offering Configure options
 * for plugin options whose one choice is already the default, unless the
 * plugin has command hooks".
 *
 * Claudius's Plugins page rendered every `userConfig` option, so an enum with
 * one choice that is also its default became a select whose only choices did
 * nothing. That option is now left out, unless the plugin ships a command
 * hook (`hasCommandHooks`, read server-side; unit-tested in
 * tests/unit/cc-parity-2.1.336-plugin-options-offerable.test.ts). A plugin
 * whose only option is such a no-op shows no Options section at all.
 *
 * `/api/plugins` is mocked; nothing is written to disk.
 *
 * Screenshot target: docs/cc-parity/2.1.336/plugin-option-default.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.336");
mkdirSync(SHOTS_DIR, { recursive: true });

const REGION = {
  name: "region",
  type: "enum",
  title: "Region",
  description: "Where the deploy bot runs. Only one region is available today.",
  default: "us-east-1",
  options: ["us-east-1"],
};
const TIER = {
  name: "tier",
  type: "enum",
  title: "Tier",
  description: "Which plan the bot bills against.",
  default: "free",
  options: ["free", "pro"],
};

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

async function mockPlugins(page: Page): Promise<void> {
  await page.route(
    (url) => url.pathname === "/api/plugins",
    async (route: Route) => {
      if (route.request().method() !== "GET") {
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
              enabledPlugins: { "deploybot@acme": true, "hookbot@acme": true, "regionbot@acme": true },
            },
            emptyScope("project", "/home/user/acme/.claude/settings.json"),
            emptyScope("local", "/home/user/acme/.claude/settings.local.json"),
          ],
          installed: [
            {
              name: "deploybot",
              source: "deploybot@acme",
              path: "/home/user/.claude/plugins/cache/acme/deploybot",
              version: "2.0.0",
              description: "Deploys the current branch. One region today, more later.",
              userConfig: [REGION, TIER],
            },
            {
              name: "hookbot",
              source: "hookbot@acme",
              path: "/home/user/.claude/plugins/cache/acme/hookbot",
              version: "1.1.0",
              description: "Same options, but its command hooks read them from settings.",
              userConfig: [REGION],
              hasCommandHooks: true,
            },
            {
              name: "regionbot",
              source: "regionbot@acme",
              path: "/home/user/.claude/plugins/cache/acme/regionbot",
              version: "0.3.0",
              description: "Only option is the single region, already the default.",
              userConfig: [REGION],
            },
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
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockPlugins(page);
});

test("a single-choice option that is already the default is not offered", async ({ page }) => {
  await page.goto("/plugins");
  const rows = page.getByTestId("plugin-row");
  const deploy = rows.and(page.locator('[data-plugin-id="deploybot@acme"]'));
  const hook = rows.and(page.locator('[data-plugin-id="hookbot@acme"]'));
  const region = rows.and(page.locator('[data-plugin-id="regionbot@acme"]'));
  await expect(deploy).toBeVisible({ timeout: 15_000 });

  await deploy.getByRole("button", { name: /deploybot/ }).click();
  await expect(deploy.getByTestId("plugin-option-tier")).toBeVisible();
  await expect(deploy.getByTestId("plugin-option-region")).toHaveCount(0);

  // Command hooks can read the saved value, so the option stays.
  await hook.getByRole("button", { name: /hookbot/ }).click();
  await expect(hook.getByTestId("plugin-option-region")).toBeVisible();

  // Nothing left to configure: no Options section at all.
  await region.getByRole("button", { name: /regionbot/ }).click();
  await expect(region.getByText("Only option is the single region")).toBeVisible();
  await expect(region.locator('[data-testid^="plugin-option-"]')).toHaveCount(0);

  await deploy.evaluate((el) => el.scrollIntoView({ block: "start" }));
  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "plugin-option-default.png") });
});
