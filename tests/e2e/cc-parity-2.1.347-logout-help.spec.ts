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
  // The inline command is a pill like every other inline <code> on /usage.
  await expect(section.locator("p code", { hasText: "claude auth logout" })).toHaveClass(/rounded/);
  // Claudius only stores the account profiles added here, and those aren't
  // signed out by the CLI — the copy points at Accounts for them.
  await expect(section).toContainText("Claudius stores only the account profiles you add on this page");
  await expect(section).toContainText("doesn't sign out a Claudius account profile");
  await expect(section.locator('a[href="#accounts"]')).toHaveText("Accounts");

  // The raw rm is still there, but only as a fallback that says it skips MCP.
  const snippet = section.locator("pre");
  await expect(snippet).toContainText("Fallback without the claude CLI on PATH — does NOT revoke MCP logins");
  await expect(snippet).toContainText("Linux/Windows only — on macOS the sign-in is in the Keychain");
  await expect(snippet).toContainText("rm ~/.claude/.credentials.json");
  // The CLI command comes first.
  const text = (await snippet.textContent()) ?? "";
  expect(text.indexOf("claude auth logout")).toBeLessThan(text.indexOf("rm ~/.claude/.credentials.json"));

  // Let the header's "loading…" settle so the shot isn't mid-fetch.
  await expect(page.getByText("loading…", { exact: true })).toHaveCount(0, { timeout: 15_000 });
  await page.screenshot({ path: resolve(SHOTS_DIR, "logout-help.png") });
});

test("/logout toasts the CLI sign-out and points at Accounts for a Claudius profile", async ({ page }) => {
  // Same empty open-tabs stub as the 2.1.284 /rate-limit-options spec, so
  // restored tabs can't block router.push("/usage").
  await page.route("**/api/sessions/open-tabs*", async (route) => {
    if (route.request().method() === "PUT") return route.fulfill({ json: { ok: true } });
    return route.fulfill({ json: { activeId: null, tabs: [] } });
  });
  // The toast lives in the chat surface, so it unmounts once router.push
  // ("/usage") commits. On a loaded machine that can land between the toast's
  // visibility check and its text checks. Hold the /usage navigation request
  // until the toast has been read, then let it through.
  let releaseUsage!: () => void;
  const usageHeld = new Promise<void>((r) => (releaseUsage = r));
  await page.route(
    (url) => url.pathname === "/usage",
    async (route) => {
      await usageHeld;
      await route.fallback();
    },
  );
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("/logout");
  await page.getByTestId("prompt-send").click();

  const toast = page.getByTestId("chat-toast");
  await expect(toast).toBeVisible({ timeout: 5_000 });
  await expect(toast).toContainText("claude auth logout");
  await expect(toast).toContainText("Claudius account profile in Usage → Accounts");
  releaseUsage();
  await expect(page).toHaveURL(/\/usage$/, { timeout: 15_000 });
});
