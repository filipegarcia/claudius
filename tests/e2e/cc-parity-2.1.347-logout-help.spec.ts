/**
 * CC 2.1.347 parity — "/logout and claude auth logout … ask MCP servers to
 * revoke recently used logins" and "warning … names the MCP server logins
 * that could not be revoked".
 *
 * Claudius has no logout of its own: `/logout` routes to /usage, whose
 * "Logout / clear credentials" section used to tell users to
 * `rm ~/.claude/.credentials.json`. That skips the MCP-login revocation (and
 * on macOS the sign-in is in the Keychain anyway). The section now leads with
 * `claude auth logout` and keeps the `rm` only as a labelled fallback.
 *
 * `/api/accounts` is mocked so the page renders the same with no profiles.
 *
 * Screenshot target: docs/cc-parity/2.1.347/logout-help.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.347");
mkdirSync(SHOTS_DIR, { recursive: true });

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await page.route("**/api/accounts", async (route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({ json: { profiles: [], activeProfileId: null, autoRotateOnRateLimit: false } });
  });
});

test("the Usage page's logout help recommends claude auth logout (revokes MCP logins)", async ({ page }) => {
  await page.goto("/usage");

  const section = page.getByTestId("usage-logout-help");
  await section.scrollIntoViewIfNeeded();
  await expect(section).toBeVisible();
  await expect(section).toContainText("Logout / clear credentials");
  await expect(section).toContainText("claude auth logout");
  await expect(section).toContainText(/MCP server/);
  await expect(section).toContainText("couldn't revoke");

  // The raw rm is still there, but only as a fallback that says it skips MCP.
  const snippet = section.locator("pre");
  await expect(snippet).toContainText("Fallback without the claude CLI on PATH — does NOT revoke MCP logins");
  await expect(snippet).toContainText("rm ~/.claude/.credentials.json");
  // The CLI command comes first.
  const text = (await snippet.textContent()) ?? "";
  expect(text.indexOf("claude auth logout")).toBeLessThan(text.indexOf("rm ~/.claude/.credentials.json"));

  await page.screenshot({ path: resolve(SHOTS_DIR, "logout-help.png") });
});
