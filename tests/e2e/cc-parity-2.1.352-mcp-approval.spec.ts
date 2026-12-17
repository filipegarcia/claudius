/**
 * CC 2.1.352 — "Improved `/mcp` to list a project's `.mcp.json` servers that
 * are pending approval or were rejected, with what to do about each".
 *
 * Claudius's /mcp page already listed every `.mcp.json` server and marked
 * rejected ones (CC 2.1.327), but only said *where* a server was turned off,
 * and gave a project server the session didn't load generic advice. Now
 * `GET /api/mcp` flags a project server no settings file approves
 * (`pendingApproval`) and the page says how to approve it, and a rejected
 * server's hint says how to undo the rejection.
 *
 * /api/mcp and /api/sessions are mocked, so no real .mcp.json is touched.
 *
 * Screenshot target: docs/cc-parity/2.1.352/mcp-approval.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.352");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000000002352";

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

  // `docs` (user) is live. `linear` (project) is approved but the session
  // didn't load it; `github` (project) is approved by nothing, so it's
  // pending; `sentry` (project) is in `disabledMcpjsonServers`.
  await page.route("**/api/mcp?*", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    const withSession = new URL(route.request().url()).searchParams.get("sessionId") === FAKE_SESSION_ID;
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        configured: [
          { scope: "user", name: "docs", config: { command: "npx", args: ["-y", "server-docs"] } },
          { scope: "project", name: "linear", config: { type: "http", url: "https://mcp.linear.app/mcp" } },
          {
            scope: "project",
            name: "github",
            config: { type: "http", url: "https://api.githubcopilot.com/mcp/" },
            pendingApproval: true,
          },
          {
            scope: "project",
            name: "sentry",
            config: { type: "http", url: "https://mcp.sentry.dev/mcp" },
            rejected: true,
          },
        ],
        status: withSession ? [{ name: "docs", status: "connected", tools: [{ name: "search" }] }] : null,
        statusError: null,
      }),
    });
  });
});

test("project servers pending approval or rejected say what to do", async ({ page }) => {
  await page.goto("/mcp");
  await expect(page.getByTestId("mcp-status-badge-docs")).toBeVisible({ timeout: 15_000 });

  const pending = page.getByTestId("mcp-pending-hint-github");
  await expect(pending).toContainText("Pending approval");
  await expect(pending).toContainText("enabledMcpjsonServers");
  await expect(pending).toContainText("enableAllProjectMcpServers");
  await expect(pending.getByRole("link", { name: "Settings" })).toHaveAttribute("href", /\/settings#mcp$/);
  // The generic "approve it under MCP" tail isn't repeated after the pending copy.
  await expect(page.getByTestId("mcp-not-loaded-hint-github")).not.toContainText("If it still doesn't load");

  // An approved project server the session didn't load keeps the generic advice.
  const linear = page.getByTestId("mcp-not-loaded-hint-linear");
  await expect(linear).toContainText("Not loaded in this session. Start a new chat to connect it.");
  await expect(page.getByTestId("mcp-pending-hint-linear")).toHaveCount(0);

  const rejected = page.getByTestId("mcp-rejected-hint-sentry");
  await expect(rejected).toContainText("Rejected in Settings (disabledMcpjsonServers)");
  await expect(rejected).toContainText("remove its name from that list");

  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "mcp-approval.png"), fullPage: false });
});
