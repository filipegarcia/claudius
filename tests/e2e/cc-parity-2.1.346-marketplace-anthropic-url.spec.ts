/**
 * Claude Code 2.1.346 parity — "Fixed the error for adding an Anthropic web
 * address as a plugin marketplace, which now names the official marketplace
 * to add instead".
 *
 * Claudius's "Extra known marketplaces" form writes `extraKnownMarketplaces`
 * itself, so the engine's add-time refusal never runs. `lintMarketplaceUrl`
 * now flags a URL source pointing at an Anthropic website (e.g.
 * https://claude.com/plugins) as the user types — naming the GitHub source
 * anthropics/claude-plugins-official instead — and Add stays disabled (the
 * server-side add refuses it too).
 *
 * `/api/plugins` is mocked — nothing is added or written to disk.
 *
 * Screenshot target: docs/cc-parity/2.1.346/marketplace-anthropic-url.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.346");
mkdirSync(SHOTS_DIR, { recursive: true });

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

async function mockPluginsBackend(page: Page, posts: Array<Record<string, unknown>>): Promise<void> {
  // A predicate (not `**/api/plugins?*`) so the query-less POST is caught too.
  await page.route(
    (url) => url.pathname === "/api/plugins",
    async (route: Route) => {
      const req = route.request();
      if (req.method() === "POST") {
        posts.push(req.postDataJSON() as Record<string, unknown>);
        return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
      }
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          cwd: process.cwd(),
          scopes: [
            {
              ...emptyScope("user", "/home/user/.claude/settings.json"),
              extraKnownMarketplaces: [
                {
                  name: "acme-tools",
                  kind: "github",
                  label: "acme/claude-plugins",
                  headerKeys: [],
                  hasHeadersHelper: false,
                },
              ],
            },
            emptyScope("project", "/home/user/acme/.claude/settings.json"),
            emptyScope("local", "/home/user/acme/.claude/settings.local.json"),
          ],
          installed: [],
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

test("adding an Anthropic website as a URL marketplace names the official marketplace", async ({ page }) => {
  const posts: Array<Record<string, unknown>> = [];
  await mockPluginsBackend(page, posts);
  await page.goto("/plugins");

  const nameInput = page.getByTestId("marketplace-name-input");
  await expect(nameInput).toBeVisible({ timeout: 15_000 });
  const sourceInput = page.getByTestId("marketplace-source-input");
  const add = page.getByTestId("marketplace-add-button");
  const warning = page.getByTestId("marketplace-ref-warning");

  await nameInput.fill("my-market");
  await page.getByTestId("marketplace-kind-select").selectOption("url");
  await sourceInput.fill("https://claude.com/plugins");

  await expect(warning).toBeVisible();
  await expect(warning).toContainText("https://claude.com/plugins is an Anthropic website");
  await expect(warning).toContainText("can't be used as a plugin marketplace");
  await expect(warning).toContainText("To add the official marketplace, use the GitHub source anthropics/claude-plugins-official");
  await expect(add).toBeDisabled();
  await sourceInput.press("Enter");
  expect(posts).toHaveLength(0);

  await warning.evaluate((el) => el.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(300);
  await page.screenshot({ path: resolve(SHOTS_DIR, "marketplace-anthropic-url.png"), fullPage: false });

  // A raw marketplace.json URL (even for the official repo) is still accepted.
  await sourceInput.fill(
    "https://raw.githubusercontent.com/anthropics/claude-plugins-official/main/.claude-plugin/marketplace.json",
  );
  await expect(warning).toHaveCount(0);
  await expect(add).toBeEnabled();
  expect(posts).toHaveLength(0);
});
