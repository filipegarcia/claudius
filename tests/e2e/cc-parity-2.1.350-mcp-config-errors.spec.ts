/**
 * CC 2.1.349 — "[VSCode] Fixed the MCP servers dialog giving no reason when a
 * server didn't load because of a mistake in its config, such as a missing
 * `type` or invalid JSON in `.mcp.json`".
 *
 * Claudius's /mcp page had the same gap. An unparseable `.mcp.json` 500'd
 * `GET /api/mcp`, so every server vanished and the header showed bare parser
 * text that didn't name the file. An entry with a `url` but no `type` rendered
 * as `[?]` with no reason. The route now reports broken files in
 * `configFileErrors` (unit-tested in
 * tests/unit/cc-parity-2.1.350-mcp-config-errors.test.ts) and each malformed
 * entry in `configErrors`. The page shows a banner naming the file, plus a
 * "config error" chip and a reason on the row.
 *
 * /api/mcp and /api/sessions are mocked, so no real .mcp.json is touched.
 *
 * Screenshot target: docs/cc-parity/2.1.350/mcp-config-errors.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.350");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000000002350";
const MISSING_TYPE = 'missing "type" — a server with a "url" needs "type": "http" (or "sse")';

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);

  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify([{ id: FAKE_SESSION_ID, cwd: process.cwd() }]),
    });
  });

  await page.route("**/api/mcp?*", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    const withSession = new URL(route.request().url()).searchParams.get("sessionId") === FAKE_SESSION_ID;
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        // The user-scope servers still list even though ~/.claude/mcp.json is broken.
        configured: [
          { scope: "user", name: "docs", config: { command: "npx", args: ["-y", "server-docs"] } },
          {
            scope: "local",
            name: "linear",
            config: { url: "https://mcp.linear.app/mcp" },
            configErrors: [MISSING_TYPE],
          },
          // A non-object entry used to crash the row (`"url" in "npx foo"`).
          {
            scope: "project",
            name: "scratch",
            config: "npx scratch-mcp",
            configErrors: ['isn\'t a JSON object — each server needs { "command": … } or { "type": "http", "url": … }'],
          },
        ],
        configFileErrors: [
          {
            displayPath: "~/.claude/mcp.json",
            reason:
              "invalid JSON at position 58 (line 4 column 5)",
          },
        ],
        status: withSession ? [{ name: "docs", status: "connected", tools: [{ name: "search" }] }] : null,
        statusError: null,
      }),
    });
  });
});

test.describe("CC 2.1.349 — /mcp says why a server didn't load", () => {
  test("names the broken config file and the malformed entry", async ({ page }) => {
    await page.goto("/mcp");

    const banner = page.getByTestId("mcp-config-file-error");
    await expect(banner).toBeVisible({ timeout: 15_000 });
    await expect(banner).toContainText("~/.claude/mcp.json");
    await expect(banner).toContainText("invalid JSON");
    await expect(banner).toContainText("aren't loaded until it's fixed");

    // Valid servers from other files still list.
    await expect(page.getByTestId("mcp-status-badge-docs")).toHaveText(/connected/i);

    // The malformed entry has a chip on the collapsed row and a reason when opened.
    await expect(page.getByTestId("mcp-config-error-badge-linear")).toHaveText(/config error/i);
    // The collapsed row says why, instead of "start a new chat to connect it".
    await expect(page.getByTestId("mcp-config-error-hint-linear")).toContainText(MISSING_TYPE);
    await expect(page.getByTestId("mcp-not-loaded-hint-linear")).toHaveCount(0);
    // A non-object entry renders (it used to crash the page) with its reason.
    await expect(page.getByTestId("mcp-config-error-hint-scratch")).toContainText("isn't a JSON object");

    await page.waitForTimeout(150);
    await page.screenshot({ path: resolve(SHOTS_DIR, "mcp-config-errors.png"), fullPage: false });
  });
});
