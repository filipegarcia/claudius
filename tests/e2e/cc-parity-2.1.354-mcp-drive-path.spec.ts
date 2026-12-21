/**
 * CC 2.1.354 — "Fixed a missing warning for MCP deny and ask rules with a
 * C:/ path and no parameter name".
 *
 * `mcp__fs__read_file(C:/repo/**)` loads (CC 2.1.352 accepts deny/ask rules on
 * one MCP parameter), but the engine reads `C` as the parameter name, so the
 * rule never matches. /permissions now warns as it's typed (it still adds)
 * and flags such a rule already in the file. Allow rules with parentheses
 * are refused outright, so they get the refusal, not this warning.
 *
 * GET/POST `/api/settings/permissions` are mocked, so no settings file is
 * touched. Pure lint: tests/unit/cc-parity-2.1.354-mcp-drive-path.test.ts.
 *
 * Screenshot target: docs/cc-parity/2.1.354/mcp-drive-path-warning.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.354");
mkdirSync(SHOTS_DIR, { recursive: true });

const EMPTY_RULES = { allow: [], ask: [], deny: [] };
const RULE = "mcp__fs__read_file(C:/repo/**)";

test("/permissions warns about an MCP deny rule with a C:/ path and no parameter name", async ({ page }) => {
  const posts: Array<Record<string, unknown>> = [];
  await page.route("**/api/settings/permissions**", async (route: Route) => {
    const req = route.request();
    if (req.method() === "GET") {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          user: EMPTY_RULES,
          // Already in the file: an ask rule with the same mistake.
          project: { allow: [], ask: ["mcp__fs__write_file(D:/data/**)"], deny: [] },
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

  await page.goto("/permissions");

  // The saved ask rule carries the warning icon (and isn't "skipped").
  await expect(page.getByText("mcp__fs__write_file(D:/data/**)")).toBeVisible({ timeout: 15_000 });
  const icon = page.getByTestId("permission-rule-mcp-drive-path-warning-icon");
  await expect(icon).toHaveCount(1);
  await expect(icon).toHaveAttribute("title", /This looks like a Windows path, not a parameter name/);
  await expect(page.getByTestId("permission-rule-skipped-icon")).toHaveCount(0);

  // Allow: refused on Add, and no drive-path warning (it'd be wrong advice there).
  const allow = page.getByPlaceholder("add rule").nth(0);
  await allow.fill(RULE);
  await expect(page.getByTestId("permission-rule-mcp-drive-path-warning")).toHaveCount(0);
  await allow.fill("");

  // Deny: the warning shows while typing; the rule still adds.
  const deny = page.getByPlaceholder("add rule").nth(2);
  await deny.fill(RULE);
  const warning = page.getByTestId("permission-rule-mcp-drive-path-warning");
  await expect(warning).toBeVisible();
  await expect(warning).toContainText("This looks like a Windows path, not a parameter name");
  await expect(warning).toContainText("param:value");
  await expect(warning).toContainText("mcp__fs__read_file(path:C:/repo/**)");
  await expect(warning).toContainText("The rule will still save as typed.");
  await expect(page.getByTestId("permission-rule-refused")).toHaveCount(0);

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "mcp-drive-path-warning.png"), fullPage: false });

  await deny.press("Enter");
  await expect.poll(() => posts.length).toBe(1);
  expect(posts[0]).toMatchObject({ scope: "project", ruleDelta: { kind: "deny", add: [RULE] } });

  // A real parameter name clears the warning.
  await deny.fill("mcp__fs__read_file(path:C:/repo/**)");
  await expect(page.getByTestId("permission-rule-mcp-drive-path-warning")).toHaveCount(0);
});
