/**
 * CC 2.1.352 — "Added support in settings files for deny and ask rules on one
 * parameter of an MCP tool, such as `mcp__github__create_pull_request(repo:acme*)`".
 *
 * Claudius's /permissions page ports the engine's rule validator (CC 2.1.332),
 * which refused every MCP rule with parentheses: Add was blocked and such a
 * rule already in the file got the red "skipped at start" icon. Deny and ask
 * rules on one tool now add and show clean; an allow rule with parentheses,
 * which the engine still skips, is still refused with the reason
 * (unit-tested in tests/unit/cc-parity-2.1.352-mcp-param-rules.test.ts).
 *
 * GET/POST `/api/settings/permissions` are mocked, so no settings file is
 * touched.
 *
 * Screenshot target: docs/cc-parity/2.1.352/mcp-param-rules.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.352");
mkdirSync(SHOTS_DIR, { recursive: true });

const EMPTY_RULES = { allow: [], ask: [], deny: [] };
const RULE = "mcp__github__create_pull_request(repo:acme*)";

test("/permissions adds a deny rule on one MCP tool's parameter", async ({ page }) => {
  const posts: Array<Record<string, unknown>> = [];
  await page.route("**/api/settings/permissions**", async (route: Route) => {
    const req = route.request();
    if (req.method() === "GET") {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          user: EMPTY_RULES,
          // Already in the file: an ask rule on one parameter.
          project: { allow: [], ask: ["mcp__linear__create_issue(team:ENG)"], deny: [] },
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

  // The existing ask rule is not flagged as skipped any more.
  await expect(page.getByText("mcp__linear__create_issue(team:ENG)")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("permission-rule-skipped-icon")).toHaveCount(0);

  // An allow rule with parentheses is still refused, with the reason.
  const allow = page.getByPlaceholder("add rule").nth(0);
  await allow.fill(RULE);
  await allow.press("Enter");
  await expect(page.getByTestId("permission-rule-refused")).toContainText(
    "Parentheses in an MCP rule work only in deny and ask rules on one tool",
  );
  expect(posts).toHaveLength(0);
  await allow.fill("");

  // Columns render Allow, Ask, Deny — the third box is Deny.
  const deny = page.getByPlaceholder("add rule").nth(2);
  await deny.fill(RULE);
  await expect(page.getByTestId("permission-rule-refused")).toHaveCount(0);
  await deny.press("Enter");
  await expect.poll(() => posts.length).toBe(1);
  expect(posts[0]).toMatchObject({ scope: "project", ruleDelta: { kind: "deny", add: [RULE] } });
  await expect(deny).toHaveValue("");

  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "mcp-param-rules.png"), fullPage: false });
});
